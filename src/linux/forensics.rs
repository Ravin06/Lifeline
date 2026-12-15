//! Linux evidence for `crate::forensics`: battery (sysfs), radios and
//! disconnect reasons (NetworkManager), the route table, and the journal.

use std::process::Command;
use std::time::Duration;

use chrono::{Local, TimeZone};

use crate::forensics::{Disconnect, LinkFacts, Power, RadioFacts, SysEvent};

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn power() -> Power {
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else {
        return Power::default();
    };
    let read = |p: &std::path::Path, f: &str| std::fs::read_to_string(p.join(f)).ok().map(|s| s.trim().to_string());
    let (mut battery, mut ac_online) = (None::<(Option<u8>, String)>, None::<bool>);
    for e in dir.flatten() {
        let p = e.path();
        match read(&p, "type").as_deref() {
            Some("Battery") if read(&p, "scope").as_deref() != Some("Device") => {
                battery = Some((read(&p, "capacity").and_then(|c| c.parse().ok()), read(&p, "status").unwrap_or_default()));
            }
            Some("Mains") | Some("USB") => {
                if read(&p, "online").as_deref() == Some("1") {
                    ac_online = Some(true);
                } else {
                    ac_online.get_or_insert(false);
                }
            }
            _ => {}
        }
    }
    let Some((percent, status)) = battery else {
        return Power::default();
    };
    let on_battery = match ac_online {
        Some(on) => Some(!on),
        None => Some(status == "Discharging"),
    };
    Power { on_battery, percent }
}

pub fn boot_time_ms() -> i64 {
    std::fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("btime ").and_then(|v| v.trim().parse::<i64>().ok())))
        .map_or(0, |s| s * 1000)
}

pub fn radio() -> RadioFacts {
    // "enabled:enabled" = WIFI-HW:WIFI
    let out = run("nmcli", &["-t", "-f", "WIFI-HW,WIFI", "radio"]).unwrap_or_default();
    let mut it = out.trim().split(':');
    let hw = it.next().unwrap_or("");
    let sw = it.next().unwrap_or("");
    RadioFacts { off: sw == "disabled", hw_off: hw == "disabled", airplane: false }
}

pub fn link(dev: &str) -> LinkFacts {
    let mut out = LinkFacts::default();
    if let Some(s) = run("ip", &["-4", "-o", "addr", "show", "dev", dev]) {
        for l in s.lines() {
            if let Some(addr) = l.split_whitespace().skip_while(|w| *w != "inet").nth(1) {
                if addr.starts_with("169.254.") {
                    out.self_assigned = true;
                } else {
                    out.has_ip = true;
                }
            }
        }
    }
    // /proc/net/route: Iface Destination Gateway ... in little-endian hex.
    if let Ok(t) = std::fs::read_to_string("/proc/net/route") {
        for l in t.lines().skip(1) {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() > 2 && f[0] == dev && f[1] == "00000000" {
                if let Ok(g) = u32::from_str_radix(f[2], 16) {
                    let b = g.to_le_bytes();
                    out.gateway = Some(format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3]));
                }
            }
        }
    }
    out
}

pub fn gateway_alive(gw: &str) -> bool {
    let Ok(ip) = gw.parse::<std::net::Ipv4Addr>() else { return false };
    let pinged = Command::new("ping")
        .args(["-c", "2", "-W", "1", "-q", gw])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    pinged || crate::forensics::tcp_alive(ip)
}

/// No background listener needed: NetworkManager logs every state change.
pub fn watch_disconnects() {}

fn explain_nm_reason(r: &str) -> (String, bool) {
    let by_user = matches!(r, "user-requested" | "user-disconnected");
    let text = match r {
        "user-requested" | "user-disconnected" => "disconnect requested on this machine",
        "supplicant-disconnect" => "the access point dropped the connection",
        "ssid-not-found" => "the network disappeared",
        "supplicant-timeout" | "supplicant-failed" => "couldn't re-authenticate with the network",
        "no-secrets" => "the Wi-Fi password was rejected",
        "ip-config-unavailable" | "dhcp-failed" | "dhcp-error" => "the router didn't hand out an address",
        "carrier-changed" | "carrier" => "the link went down",
        "sleeping" => "the machine went to sleep",
        "removed" => "the adapter was removed",
        other => return (format!("NetworkManager: {other}"), false),
    };
    (text.into(), by_user)
}

/// The most recent time NetworkManager said `dev` left the connected state,
/// within `within`, with its reason.
pub fn last_disconnect(dev: &str, within: Duration) -> Option<Disconnect> {
    let since = format!("-{}s", within.as_secs().max(10));
    let out = run("journalctl", &["-u", "NetworkManager", "--since", &since, "-o", "short-unix", "--no-pager", "-q"])?;
    let needle = format!("device ({dev}): state change: activated -> ");
    let line = out.lines().rev().find(|l| l.contains(&needle))?;
    let t: f64 = line.split_whitespace().next()?.parse().ok()?;
    let reason = line.split("(reason '").nth(1)?.split('\'').next()?;
    let (text, by_user) = explain_nm_reason(reason);
    Some(Disconnect { at: Local.timestamp_millis_opt((t * 1000.0) as i64).single()?, reason: text, by_user })
}

/// What the journal says about the previous boot's ending (if the machine
/// rebooted since `since_ms`) and about the Lifeline service being stopped.
pub fn system_events(since_ms: i64) -> Vec<(i64, SysEvent)> {
    let mut res = Vec::new();
    let now = Local::now().timestamp_millis();
    if boot_time_ms() > since_ms {
        // The last lines of the previous boot tell a clean shutdown from a
        // crash or power cut (needs a persistent journal).
        match run("journalctl", &["-b", "-1", "-n", "80", "-o", "cat", "--no-pager", "-q"]) {
            Some(tail) if !tail.trim().is_empty() => {
                let reboot = tail.contains("Reached target System Reboot") || tail.contains("reboot: Restarting");
                let off = tail.contains("Reached target System Power Off") || tail.contains("reboot: Power down") || tail.contains("Shutting down.");
                let ev = if reboot || off { SysEvent::Shutdown { by: None, restart: reboot } } else { SysEvent::Unexpected };
                res.push((boot_time_ms() - 1, ev));
            }
            _ => {}
        }
    } else if let Some(out) = run("journalctl", &["-u", "lifeline", "--since", &format!("-{}s", (now - since_ms) / 1000 + 60), "-o", "cat", "--no-pager", "-q"]) {
        if out.contains("Stopping") || out.contains("Stopped") {
            res.push((now, SysEvent::ServiceStopped));
        }
    }
    if let Some(out) = run("journalctl", &["--since", &format!("-{}s", (now - since_ms) / 1000 + 60), "-t", "systemd-sleep", "-o", "short-unix", "--no-pager", "-q"]) {
        for l in out.lines() {
            let t = l.split_whitespace().next().and_then(|t| t.parse::<f64>().ok()).map_or(now, |t| (t * 1000.0) as i64);
            if l.contains("Entering sleep") || l.contains("Performing sleep") {
                res.push((t, SysEvent::Sleep));
            } else if l.contains("System returned from sleep") {
                res.push((t, SysEvent::Wake));
            }
        }
    }
    res
}
