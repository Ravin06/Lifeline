//! Working out *why* the connection went down.
//!
//! Two kinds of evidence:
//!
//! * **Live**: the moment an outage is confirmed (before Lifeline touches
//!   anything), it gathers facts. Is the Wi-Fi radio off, and did Lifeline do
//!   that? Is airplane mode on? Why did the adapter say it disconnected, and
//!   how strong was the signal just before? Did the router give out an
//!   address, and does the router still answer? Did the PC just wake from
//!   sleep? `diagnose` turns those facts into a plain-English cause.
//! * **After the fact**: a heartbeat file is written on every check. If
//!   Lifeline starts and the last heartbeat wasn't a clean exit, something
//!   stopped it: a shutdown, a crash, a power cut or a flat battery.
//!   `explain_gap` reads the heartbeat, the OS event log or journal and the
//!   last known battery level to say which.

use std::path::PathBuf;

use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};

use crate::config;

#[cfg(windows)]
pub use crate::win::forensics as plat;
#[cfg(target_os = "linux")]
pub use crate::linux::forensics as plat;

// ---- shared facts -----------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Power {
    /// None on machines without a battery (or when unknown).
    pub on_battery: Option<bool>,
    pub percent: Option<u8>,
}

impl Power {
    fn describe(&self) -> Option<String> {
        match (self.on_battery, self.percent) {
            (Some(true), Some(p)) => Some(format!("on battery at {p}%")),
            (Some(true), None) => Some("on battery".into()),
            (Some(false), Some(p)) => Some(format!("plugged in ({p}%)")),
            (Some(false), None) => Some("plugged in".into()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RadioFacts {
    /// The Wi-Fi radio is switched off in software (Quick Settings, nmcli...).
    pub off: bool,
    /// Disabled by a hardware switch, Fn key or the BIOS.
    pub hw_off: bool,
    pub airplane: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkFacts {
    pub has_ip: bool,
    /// A 169.254.x.x address: DHCP failed.
    pub self_assigned: bool,
    pub gateway: Option<String>,
}

/// What the adapter or OS reported when Wi-Fi last disconnected.
#[derive(Clone, Debug, PartialEq)]
pub struct Disconnect {
    pub at: DateTime<Local>,
    pub reason: String,
    /// The OS says the user (or an app acting for them) asked for it.
    pub by_user: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CauseKind {
    /// The user, or something on this PC, turned Wi-Fi off or disconnected.
    User,
    /// The PC just woke from sleep.
    Wake,
    /// Wi-Fi dropped: kicked off, signal faded, network vanished.
    Wifi,
    /// Connected, but the router misbehaved (no address, not answering).
    Router,
    /// The router is fine; the internet behind it isn't.
    Upstream,
    Dns,
    Vpn,
    /// The PC itself was off, asleep or crashed.
    Host,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cause {
    pub kind: CauseKind,
    /// One short line, e.g. "Wi-Fi was switched off on this PC".
    pub title: String,
    /// The facts behind it, one per line.
    pub evidence: Vec<String>,
}

/// Everything known at the moment an outage was confirmed.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub radio: RadioFacts,
    pub adapter_present: bool,
    pub wifi_connected: bool,
    pub ssid: Option<String>,
    /// The network Lifeline last saw working.
    pub last_ssid: Option<String>,
    /// Signal quality (0–100) on the last good check.
    pub last_signal: Option<u8>,
    /// A disconnect reported shortly before the outage (not one Lifeline caused).
    pub disconnect: Option<Disconnect>,
    pub link: LinkFacts,
    /// Some(true) if the router answered, Some(false) if it didn't, None if
    /// there was no router to ask.
    pub gateway_alive: Option<bool>,
    /// Only name lookups failed.
    pub dns_only: bool,
    pub vpn: Option<String>,
    /// Seconds since the PC woke from sleep, if it did recently.
    pub woke_secs_ago: Option<u64>,
    pub power: Power,
}

pub const WEAK_SIGNAL: u8 = 30;

/// Turns the facts into the most likely cause. The first match wins, from
/// the most certain cause to the least.
pub fn diagnose(f: &Facts) -> Cause {
    let mut ev = Vec::new();
    let net = f.ssid.clone().or_else(|| f.last_ssid.clone());
    let on = |n: &Option<String>| n.as_ref().map(|s| format!(" from \"{s}\"")).unwrap_or_default();
    if let Some(p) = f.power.describe() {
        ev.push(format!("PC was {p}"));
    }
    let cause = |kind, title: String, mut lines: Vec<String>, ev: &Vec<String>| {
        lines.extend(ev.iter().cloned());
        Cause { kind, title, evidence: lines }
    };

    if let Some(s) = f.woke_secs_ago.filter(|&s| s <= 120) {
        return cause(
            CauseKind::Wake,
            "PC had just woken from sleep".into(),
            vec![format!("Woke {s}s before the drop; Wi-Fi usually needs a few seconds to reconnect")],
            &ev,
        );
    }
    if f.radio.airplane {
        return cause(CauseKind::User, "Airplane mode was turned on".into(), vec!["Lifeline didn't do this".into()], &ev);
    }
    if f.radio.hw_off {
        return cause(
            CauseKind::User,
            "Wi-Fi is off at the hardware switch".into(),
            vec!["A physical switch, Fn key or the BIOS has the Wi-Fi radio disabled".into()],
            &ev,
        );
    }
    if f.radio.off {
        return cause(
            CauseKind::User,
            "Wi-Fi was switched off on this PC".into(),
            vec!["The Wi-Fi radio is off and Lifeline didn't do it: Quick Settings, a hotkey or another app".into()],
            &ev,
        );
    }
    if !f.adapter_present {
        return cause(
            CauseKind::User,
            "The Wi-Fi adapter disappeared".into(),
            vec!["It was disabled, unplugged, or its driver stopped".into()],
            &ev,
        );
    }
    if !f.wifi_connected {
        let mut lines = Vec::new();
        if let Some(d) = &f.disconnect {
            lines.push(format!("Reported at {}: {}", d.at.format("%H:%M:%S"), d.reason));
            if d.by_user {
                return cause(CauseKind::User, format!("Wi-Fi was disconnected on this PC{}", on(&net)), lines, &ev);
            }
        }
        let weak = f.last_signal.filter(|&s| s <= WEAK_SIGNAL);
        if let Some(s) = f.last_signal {
            lines.push(format!("Signal was {s}% on the last good check"));
        }
        let title = if weak.is_some() {
            format!("Wi-Fi signal faded{}", on(&net).replace(" from", " on"))
        } else if f.disconnect.is_some() {
            format!("Dropped{}", on(&net))
        } else {
            format!("Wi-Fi disconnected{}", on(&net))
        };
        if weak.is_none() && f.disconnect.is_some() {
            lines.push("Signal was fine, so the network most likely kicked this PC off".into());
        }
        return cause(CauseKind::Wifi, title, lines, &ev);
    }
    let ssid = net.clone().unwrap_or_else(|| "Wi-Fi".into());
    if f.link.self_assigned || !f.link.has_ip {
        return cause(
            CauseKind::Router,
            format!("Connected to {ssid}, but it didn't hand out an address"),
            vec![if f.link.self_assigned {
                "Windows fell back to a 169.254.x.x address: the router's DHCP didn't answer".into()
            } else {
                "No IPv4 address on the Wi-Fi adapter".into()
            }],
            &ev,
        );
    }
    if f.dns_only {
        return cause(CauseKind::Dns, "Name lookups (DNS) stopped working".into(), vec!["Raw connections still went through".into()], &ev);
    }
    let gw = f.link.gateway.clone().unwrap_or_default();
    match f.gateway_alive {
        Some(false) => cause(
            CauseKind::Router,
            "The router stopped responding".into(),
            vec![format!("Still connected to {ssid}, but the router at {gw} didn't answer ping or web")],
            &ev,
        ),
        Some(true) => {
            if let Some(v) = &f.vpn {
                cause(
                    CauseKind::Vpn,
                    format!("Traffic through {v} stopped"),
                    vec![format!("The router at {gw} answers, so the local network is fine")],
                    &ev,
                )
            } else {
                cause(
                    CauseKind::Upstream,
                    "The internet behind the router went down".into(),
                    vec![format!("The router at {gw} answers, so Wi-Fi is fine: the provider or the router's internet link is down")],
                    &ev,
                )
            }
        }
        None => cause(
            CauseKind::Unknown,
            format!("Internet unreachable while still connected to {ssid}"),
            vec!["This router doesn't answer pings even when things work, so Lifeline can't tell the router from the internet behind it".into()],
            &ev,
        ),
    }
}

// ---- heartbeat & what happened while Lifeline wasn't running ----------------

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Heartbeat {
    /// Unix ms of the last check.
    pub t: i64,
    pub clean: bool,
    #[serde(default)]
    pub power: Power,
    /// Unix ms the OS booted, to tell a restart from Lifeline alone stopping.
    #[serde(default)]
    pub boot: i64,
}

fn heartbeat_path() -> PathBuf {
    config::data_dir().join("heartbeat.json")
}

static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn beat(power: Power, clean: bool) {
    if EXITING.load(std::sync::atomic::Ordering::SeqCst) {
        return; // a clean exit was already recorded
    }
    let hb = Heartbeat { t: Local::now().timestamp_millis(), clean, power, boot: plat::boot_time_ms() };
    if let Ok(s) = serde_json::to_string(&hb) {
        // Write then rename, so a power cut can't leave a half-written file.
        let tmp = heartbeat_path().with_extension("tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, heartbeat_path());
        }
    }
}

/// Called when the user quits Lifeline, so the next start knows it was on
/// purpose.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn mark_clean_exit() {
    let power = plat::power();
    beat(power, true);
    EXITING.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn read_heartbeat() -> Option<Heartbeat> {
    serde_json::from_str(&std::fs::read_to_string(heartbeat_path()).ok()?).ok()
}

/// Something the OS logged while Lifeline was away.
#[derive(Clone, Debug, PartialEq)]
pub enum SysEvent {
    /// Someone or something asked for a shutdown or restart. `by` is the
    /// program, `restart` whether it was a restart.
    Shutdown { by: Option<String>, restart: bool },
    /// The OS shut down cleanly (no details of who asked).
    CleanStop,
    /// The OS came back from a crash, power cut or hard reset.
    Unexpected,
    Sleep,
    Wake,
    /// The Lifeline service itself was stopped or restarted (Linux).
    ServiceStopped,
}

#[derive(Clone, Debug, Serialize)]
pub struct Gap {
    /// Unix ms: the last heartbeat and when Lifeline came back.
    pub from: i64,
    pub to: i64,
    pub level: &'static str,
    #[serde(flatten)]
    pub cause: Cause,
}

fn when(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|t| t.format("%a %H:%M").to_string()).unwrap_or_default()
}

/// Works out what happened between the last heartbeat and now. Returns None
/// when Lifeline was simply quit, or the gap is too short to matter.
pub fn explain_gap(hb: &Heartbeat, now_ms: i64, boot_ms: i64, events: &[(i64, SysEvent)]) -> Option<Gap> {
    if hb.clean || hb.t <= 0 || now_ms - hb.t < 60_000 {
        return None;
    }
    let after: Vec<&SysEvent> = events.iter().filter(|(t, _)| *t >= hb.t - 120_000).map(|(_, e)| e).collect();
    let rebooted = (hb.boot > 0 && boot_ms > 0 && (boot_ms - hb.boot).abs() > 120_000)
        || after.iter().any(|e| matches!(e, SysEvent::Shutdown { .. } | SysEvent::CleanStop | SysEvent::Unexpected));
    let mut ev = vec![format!("Last heard from Lifeline {}", when(hb.t))];
    let power = hb.power.describe();
    if let Some(p) = &power {
        ev.push(format!("At that point the PC was {p}"));
    }
    let low_battery = hb.power.on_battery == Some(true) && hb.power.percent.is_some_and(|p| p <= 10);
    let slept = after.contains(&&SysEvent::Sleep);
    let gap = |level, title: String, mut lines: Vec<String>| {
        lines.extend(ev.clone());
        Some(Gap { from: hb.t, to: now_ms, level, cause: Cause { kind: CauseKind::Host, title, evidence: lines } })
    };

    if !rebooted {
        if after.contains(&&SysEvent::ServiceStopped) {
            return gap("info", "The Lifeline service was stopped or restarted".into(), vec![]);
        }
        if slept && !low_battery {
            // Asleep the whole time; nothing went wrong.
            return None;
        }
        return gap(
            "warn",
            "Lifeline stopped unexpectedly; the PC kept running".into(),
            vec!["It was closed from outside, crashed, or you signed out".into()],
        );
    }
    if let Some(SysEvent::Shutdown { by, restart }) = after.iter().find(|e| matches!(e, SysEvent::Shutdown { .. })) {
        let what = if *restart { "restarted" } else { "shut down" };
        let lines = by.iter().map(|b| format!("Requested by {}", who(b))).collect();
        let title = match by.as_deref() {
            Some(b) if is_updater(b) => format!("The PC {what} for updates"),
            _ => format!("The PC was {what}"),
        };
        return gap("info", title, lines);
    }
    if after.contains(&&SysEvent::Unexpected) || !after.contains(&&SysEvent::CleanStop) {
        if low_battery {
            let title = if slept { "Battery ran flat while the PC was asleep" } else { "The battery most likely ran out" };
            return gap("bad", title.into(), vec!["The OS didn't shut down cleanly and the battery was nearly empty".into()]);
        }
        if hb.power.on_battery == Some(true) {
            return gap(
                "bad",
                "The PC turned off unexpectedly while on battery".into(),
                vec!["The OS didn't shut down cleanly: a crash, a forced power-off or a battery fault".into()],
            );
        }
        let unknown = !after.contains(&&SysEvent::Unexpected);
        return gap(
            "bad",
            if unknown { "The PC restarted without shutting down cleanly".into() } else { "The PC lost power or crashed".into() },
            vec![if hb.power.on_battery == Some(false) {
                "It was plugged in: a power cut, a hard reset (holding the power button) or a system crash".into()
            } else {
                "A power cut, a hard reset (holding the power button) or a system crash".into()
            }],
        );
    }
    gap("info", "The PC was shut down".into(), vec![])
}

/// Whether something answers at `ip` on a web or DNS port. "Connection
/// refused" counts: it proves the device is there.
pub fn tcp_alive(ip: std::net::Ipv4Addr) -> bool {
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;
    let (tx, rx) = std::sync::mpsc::channel();
    for port in [80u16, 443, 53] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let r = TcpStream::connect_timeout(&SocketAddr::from((ip, port)), Duration::from_millis(900));
            let alive = match r {
                Ok(_) => true,
                Err(e) => e.kind() == std::io::ErrorKind::ConnectionRefused,
            };
            let _ = tx.send(alive);
        });
    }
    drop(tx);
    rx.iter().take(3).any(|a| a)
}

/// A friendlier name for the program that asked for a shutdown.
fn who(by: &str) -> String {
    let b = by.to_ascii_lowercase();
    let name = if b.starts_with("explorer") {
        "you, from the Start menu"
    } else if b.starts_with("winlogon") {
        "you, from the sign-in or Ctrl+Alt+Del screen"
    } else if b.starts_with("shutdown") {
        "the shutdown command"
    } else if is_updater(&b) {
        "Windows Update"
    } else {
        return by.to_string();
    };
    format!("{name} ({by})")
}

fn is_updater(by: &str) -> bool {
    let b = by.to_ascii_lowercase();
    ["trustedinstaller", "musocoreworker", "usoclient", "wuauclt", "unattended-upgrade", "windows update"].iter().any(|u| b.contains(u))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            adapter_present: true,
            wifi_connected: true,
            ssid: Some("Home".into()),
            link: LinkFacts { has_ip: true, self_assigned: false, gateway: Some("192.168.1.1".into()) },
            gateway_alive: Some(true),
            ..Default::default()
        }
    }

    #[test]
    fn user_switched_wifi_off() {
        let mut f = facts();
        f.wifi_connected = false;
        f.radio.off = true;
        assert_eq!(diagnose(&f).kind, CauseKind::User);
    }

    #[test]
    fn kicked_off_vs_faded() {
        let mut f = facts();
        f.wifi_connected = false;
        f.ssid = None;
        f.last_ssid = Some("Home".into());
        f.last_signal = Some(80);
        f.disconnect = Some(Disconnect { at: Local::now(), reason: "The AP deauthenticated us".into(), by_user: false });
        let c = diagnose(&f);
        assert_eq!(c.kind, CauseKind::Wifi);
        assert!(c.evidence.iter().any(|e| e.contains("kicked")));
        f.last_signal = Some(12);
        assert!(diagnose(&f).title.contains("faded"));
        f.disconnect.as_mut().unwrap().by_user = true;
        assert_eq!(diagnose(&f).kind, CauseKind::User);
    }

    #[test]
    fn router_vs_upstream() {
        let mut f = facts();
        assert_eq!(diagnose(&f).kind, CauseKind::Upstream);
        f.gateway_alive = Some(false);
        assert_eq!(diagnose(&f).kind, CauseKind::Router);
        f.link.self_assigned = true;
        assert!(diagnose(&f).title.contains("address"));
        let mut f = facts();
        f.woke_secs_ago = Some(20);
        assert_eq!(diagnose(&f).kind, CauseKind::Wake);
    }

    #[test]
    fn gaps() {
        let h = 3_600_000;
        let hb = Heartbeat { t: 10 * h, clean: false, power: Power { on_battery: Some(true), percent: Some(4) }, boot: 1000 };
        let g = explain_gap(&hb, 12 * h, 11 * h, &[(11 * h, SysEvent::Unexpected)]).unwrap();
        assert!(g.cause.title.contains("battery"));
        let g = explain_gap(&hb, 12 * h, 11 * h, &[(10 * h + 5, SysEvent::Shutdown { by: Some("TrustedInstaller.exe".into()), restart: true })]).unwrap();
        assert!(g.cause.title.contains("updates"));
        let ok = Heartbeat { clean: true, ..hb.clone() };
        assert!(explain_gap(&ok, 12 * h, 11 * h, &[]).is_none());
        let g = explain_gap(&hb, 12 * h, 1000, &[]).unwrap();
        assert!(g.cause.title.contains("Lifeline stopped"));
        let plugged = Heartbeat { power: Power { on_battery: Some(false), percent: Some(100) }, ..hb };
        let g = explain_gap(&plugged, 12 * h, 11 * h, &[(11 * h, SysEvent::Unexpected)]).unwrap();
        assert!(g.cause.title.contains("lost power"));
    }
}
