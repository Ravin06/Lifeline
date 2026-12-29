use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Seconds between checks while everything is healthy.
    pub check_interval_secs: u64,
    /// Seconds between Wi-Fi revive attempts while the connection is down.
    pub retry_interval_secs: u64,
    /// Consecutive failed checks needed before Lifeline acts (re-checked
    /// a few seconds apart, so one dropped packet never triggers a reset).
    pub failures_before_recovery: u32,
    /// How long each probe may take, in milliseconds.
    pub probe_timeout_ms: u64,
    /// After a revive, how long to wait for Wi-Fi to come back before
    /// declaring the attempt failed.
    pub settle_secs: u64,
    /// IP:port targets reached over TCP. No DNS needed, and unlike ping
    /// (ICMP) they are rarely blocked. Any one answering means "online".
    pub tcp_targets: Vec<String>,
    /// Also check Tailscale: its servers, and the client on this machine.
    pub check_tailscale: bool,
    /// When the internet works but Tailscale on this machine doesn't, start
    /// its service if it stopped, or restart it if it's stuck (restarting
    /// needs administrator or root). Never undoes "Disconnect" or a sign-out.
    pub fix_tailscale: bool,
    /// Every Nth revive attempt also restarts the Wi-Fi adapter itself.
    /// This needs Lifeline to run as administrator, and is skipped otherwise.
    /// 0 turns it off.
    pub adapter_reset_every: u32,
    /// When a VPN (ProtonVPN, WireGuard, ...) is on and the internet drops
    /// while Wi-Fi itself is still connected, wait this many seconds for the
    /// VPN to reconnect before touching Wi-Fi. Switching Wi-Fi off mid-way
    /// through a VPN reconnect only makes the VPN client fail and complain.
    /// 0 turns this off.
    pub vpn_grace_secs: u64,
    /// Install new versions of Lifeline from GitHub by itself. Off unless
    /// switched on.
    pub auto_update: bool,
    /// Show Windows notifications when the connection drops or comes back.
    pub notifications: bool,
    /// Linux only: where the web dashboard listens. Keep it on 127.0.0.1 and
    /// reach it with `ssh -L` or `tailscale serve`, or set "0.0.0.0:7878"
    /// to expose it on every interface.
    pub dashboard_addr: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            check_interval_secs: 15,
            retry_interval_secs: 30,
            failures_before_recovery: 2,
            probe_timeout_ms: 3000,
            settle_secs: 20,
            tcp_targets: vec!["1.1.1.1:443".into(), "8.8.8.8:443".into(), "9.9.9.9:443".into()],
            check_tailscale: true,
            fix_tailscale: true,
            adapter_reset_every: 3,
            vpn_grace_secs: 60,
            auto_update: false,
            notifications: true,
            dashboard_addr: "127.0.0.1:7878".into(),
        }
    }
}

const HEADER: &str = "\
# Lifeline settings. Lifeline reloads this file a few seconds after you save it.
# Delete this file to restore the defaults.
#
# check_interval_secs       seconds between checks while online
# retry_interval_secs       seconds between Wi-Fi revive attempts while offline
# failures_before_recovery  failed checks in a row before Lifeline acts
# probe_timeout_ms          how long each probe may take
# settle_secs               how long to wait for Wi-Fi to come back after a revive
# tcp_targets               IP:port targets; any one answering means online
# check_tailscale           also check Tailscale: its servers, and the client on this machine
# fix_tailscale             start Tailscale's service if it stopped, restart it if it's stuck (restart needs admin)
# adapter_reset_every       every Nth attempt also restarts the adapter (needs admin; 0 = never)
# vpn_grace_secs            with a VPN on, wait this long for it to reconnect before touching Wi-Fi (0 = off)
# auto_update               install new versions of Lifeline from GitHub by itself
# notifications             show Windows notifications
# dashboard_addr            Linux: where the web dashboard listens (default 127.0.0.1:7878)

";

/// Where config, log and state live.
///  * Windows: %LOCALAPPDATA%\Lifeline
///  * Linux:   $LIFELINE_DIR, else /var/lib/lifeline as root, else
///             $XDG_STATE_HOME/lifeline (~/.local/state/lifeline)
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Lifeline");
    #[cfg(not(windows))]
    let dir = if let Some(d) = std::env::var_os("LIFELINE_DIR") {
        PathBuf::from(d)
    } else if crate::sys::is_admin() {
        PathBuf::from("/var/lib/lifeline")
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
            .unwrap_or_else(std::env::temp_dir)
            .join("lifeline")
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

fn mtime(p: &PathBuf) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Loads config.toml, writing the defaults if it does not exist yet.
pub fn load() -> (Config, Option<SystemTime>, Option<String>) {
    let path = config_path();
    if !path.exists() {
        let body = toml::to_string_pretty(&Config::default()).unwrap_or_default();
        let _ = std::fs::write(&path, format!("{HEADER}{body}"));
    }
    let stamp = mtime(&path);
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(c) => (c.sanitized(), stamp, None),
            Err(e) => (Config::default(), stamp, Some(format!("config.toml has an error, using defaults: {e}"))),
        },
        Err(_) => (Config::default(), stamp, None),
    }
}

/// Returns a new config if the file changed since `since`.
pub fn reload_if_changed(since: Option<SystemTime>) -> Option<(Config, Option<SystemTime>, Option<String>)> {
    let now = mtime(&config_path());
    if now != since {
        Some(load())
    } else {
        None
    }
}

/// Overwrites the given fields of config.toml (from the app window), keeping
/// the rest.
pub fn save_partial(changes: &serde_json::Value) -> Result<(), String> {
    let (current, _, _) = load();
    let mut merged = serde_json::to_value(&current).map_err(|e| e.to_string())?;
    if let (Some(dst), Some(src)) = (merged.as_object_mut(), changes.as_object()) {
        for (k, v) in src {
            if dst.contains_key(k) {
                dst.insert(k.clone(), v.clone());
            }
        }
    }
    let cfg: Config = serde_json::from_value(merged).map_err(|e| e.to_string())?;
    let body = toml::to_string_pretty(&cfg.sanitized()).map_err(|e| e.to_string())?;
    std::fs::write(config_path(), format!("{HEADER}{body}")).map_err(|e| e.to_string())
}

impl Config {
    fn sanitized(mut self) -> Self {
        self.check_interval_secs = self.check_interval_secs.clamp(5, 3600);
        self.retry_interval_secs = self.retry_interval_secs.clamp(10, 3600);
        self.failures_before_recovery = self.failures_before_recovery.clamp(1, 10);
        self.probe_timeout_ms = self.probe_timeout_ms.clamp(500, 15000);
        self.settle_secs = self.settle_secs.clamp(5, 120);
        self.vpn_grace_secs = self.vpn_grace_secs.min(600);
        if self.tcp_targets.is_empty() {
            self.tcp_targets = Config::default().tcp_targets;
        }
        self
    }
}
