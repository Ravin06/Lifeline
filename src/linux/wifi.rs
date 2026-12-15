//! Wi-Fi control on Linux through NetworkManager (`nmcli`), which DGX OS,
//! Ubuntu and most desktop distros use.
//!
//! * Radio toggle:    `nmcli radio wifi off` / `on`, the same as the Wi-Fi
//!                    switch in GNOME's quick settings.
//! * Reconnect:       `nmcli connection up <profile> ifname <dev>`.
//! * Adapter restart: `ip link set <dev> down` / `up`. Needs root.
//!
//! Lifeline normally runs as a root systemd service, which may do all of this.
//! Run as a normal user, NetworkManager's polkit rules usually allow the radio
//! toggle only from a local desktop session.

use std::process::Command;
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct WifiInfo {
    pub id: String,          // device name, e.g. "wlP9s9"
    pub alias: String,       // same as id on Linux
    pub description: String, // adapter product name
    pub connected: bool,
    pub ssid: Option<String>,
    pub profile: Option<String>,
    /// Signal quality, 0–100.
    pub signal: Option<u8>,
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("`{program}` not found{}", if program == "nmcli" { " (Lifeline needs NetworkManager)" } else { "" })
        } else {
            e.to_string()
        }
    })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("{program} exited with {}", out.status) } else { err })
    }
}

fn nmcli(args: &[&str]) -> Result<String, String> {
    run("nmcli", args)
}

/// Splits one line of `nmcli -t` output: fields separated by ':', with
/// literal ':' and '\' escaped by a backslash.
fn split_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    fields.last_mut().unwrap().push(n);
                }
            }
            ':' => fields.push(String::new()),
            c => fields.last_mut().unwrap().push(c),
        }
    }
    fields
}

/// SSID and signal (0–100) of the network `dev` is on.
fn active_network(dev: &str) -> Option<(Option<String>, Option<u8>)> {
    let out = nmcli(&["-t", "-f", "ACTIVE,SSID,SIGNAL", "device", "wifi", "list", "ifname", dev, "--rescan", "no"]).ok()?;
    out.lines()
        .map(split_terse)
        .find(|f| f.first().map(String::as_str) == Some("yes"))
        .map(|f| (f.get(1).cloned().filter(|s| !s.is_empty()), f.get(2).and_then(|s| s.parse().ok())))
}

fn product(dev: &str) -> String {
    nmcli(&["-g", "GENERAL.PRODUCT", "device", "show", dev])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Wi-Fi adapter {dev}"))
}

/// The first Wi-Fi device, preferring one that is connected.
pub fn primary() -> Option<WifiInfo> {
    let out = nmcli(&["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"]).ok()?;
    let mut found: Vec<WifiInfo> = out
        .lines()
        .map(split_terse)
        .filter(|f| f.len() >= 4 && f[1] == "wifi")
        .map(|f| WifiInfo {
            id: f[0].clone(),
            alias: f[0].clone(),
            description: String::new(),
            connected: f[2].starts_with("connected"),
            ssid: None,
            profile: Some(f[3].clone()).filter(|p| !p.is_empty() && p != "--"),
            signal: None,
        })
        .collect();
    found.sort_by_key(|i| !i.connected);
    let mut info = found.into_iter().next()?;
    info.description = product(&info.id);
    if info.connected {
        let (ssid, signal) = active_network(&info.id).unwrap_or_default();
        info.ssid = ssid.or_else(|| info.profile.clone());
        info.signal = signal;
    }
    Some(info)
}

/// Asks NetworkManager to connect `dev` to a saved profile right now.
pub fn connect_profile(dev: &str, profile: &str) -> Result<(), String> {
    nmcli(&["--wait", "12", "connection", "up", "id", profile, "ifname", dev]).map(|_| ())
}

/// Drops the current Wi-Fi connection. Used when the radio can't be switched.
pub fn disconnect(dev: &str) -> Result<(), String> {
    nmcli(&["device", "disconnect", dev]).map(|_| ())
}

fn set_radio(on: bool) -> Result<(), String> {
    nmcli(&["radio", "wifi", if on { "on" } else { "off" }]).map(|_| ())
}

/// What NetworkManager lets this process do (for diagnostics).
pub fn radio_access() -> Result<Vec<String>, String> {
    let out = nmcli(&["-t", "general", "permissions"])?;
    Ok(out
        .lines()
        .map(split_terse)
        .filter(|f| f.len() >= 2 && (f[0].ends_with("enable-disable-wifi") || f[0].ends_with("network-control")))
        .map(|f| format!("{} = {}", f[0], f[1]))
        .collect())
}

/// Whether the Wi-Fi radio is currently switched off.
pub fn radio_is_off() -> bool {
    nmcli(&["radio", "wifi"]).map(|s| s.trim() == "disabled").unwrap_or(false)
}

/// Turns Wi-Fi off, waits, then turns it back on. Makes sure the radio ends
/// up on.
pub fn toggle_radio(off_for: Duration) -> Result<(), String> {
    set_radio(false)?;
    std::thread::sleep(off_for);
    let mut last = Ok(());
    for _ in 0..3 {
        last = set_radio(true);
        if last.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    last
}

/// Turns the radio on (used as a safety net).
pub fn ensure_radio_on() {
    let _ = set_radio(true);
}

/// Takes the interface down and up again, then lets NetworkManager reconnect.
/// Needs root.
pub fn restart_adapter(dev: &str, off_for: Duration) -> Result<(), String> {
    run("ip", &["link", "set", "dev", dev, "down"])?;
    std::thread::sleep(off_for);
    let mut res = run("ip", &["link", "set", "dev", dev, "up"]);
    if res.is_err() {
        std::thread::sleep(Duration::from_secs(2));
        res = run("ip", &["link", "set", "dev", dev, "up"]);
    }
    let _ = nmcli(&["device", "connect", dev]);
    res.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::split_terse;

    #[test]
    fn terse_escapes() {
        assert_eq!(split_terse(r"wlan0:wifi:connected:My\:Net"), vec!["wlan0", "wifi", "connected", "My:Net"]);
        assert_eq!(split_terse(r"a\\b:"), vec![r"a\b", ""]);
    }
}
