//! The watchdog loop: checks the connection, decides when it is really down,
//! and revives Wi-Fi until it is back.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local};

use crate::config::{self, Config};
use crate::probe::{self, Health, Report};
use crate::{sys, vpn, wifi};
use serde_json::json;

pub enum Cmd {
    CheckNow,
    ReviveNow,
    SetPaused(bool),
    NetChanged,
    /// Re-publish state (e.g. after the UI changed autostart).
    #[cfg_attr(not(windows), allow(dead_code))]
    Refresh,
    SaveSettings(serde_json::Value),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mood {
    Starting,
    Online,
    Limited,
    Offline,
    Reviving,
    Paused,
}

// The plain-text fields feed the Windows tray menu.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub mood: Mood,
    pub headline: String,
    pub wifi: String,
    pub last_check: String,
    pub stats: String,
    /// Full state for the app window, as JSON.
    pub json: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Healthy,
    Suspect(u32),
    Down,
    Paused,
}

#[derive(Clone)]
pub struct Event {
    pub at: DateTime<Local>,
    pub level: &'static str, // "ok" | "warn" | "bad" | "info"
    pub text: String,
}

#[derive(Clone)]
pub struct Outage {
    pub start: DateTime<Local>,
    pub end: Option<DateTime<Local>>,
    pub attempts: u32,
}

pub struct Watchdog {
    cfg: Config,
    cfg_stamp: Option<SystemTime>,
    rx: Receiver<Cmd>,
    publish: Box<dyn Fn(Snapshot) + Send>,

    phase: Phase,
    last: Option<Report>,
    last_check: Option<DateTime<Local>>,
    first_fail: Option<DateTime<Local>>,
    outage_start_instant: Option<Instant>,
    attempts: u32,
    next_check: Instant,
    next_revive: Option<Instant>,
    reviving: bool,
    captive_notified: bool,
    /// Set while Lifeline is giving a VPN time to reconnect instead of
    /// touching Wi-Fi.
    vpn_wait_until: Option<Instant>,
    /// Whether "Connection lost" was announced, so "Back online" is too.
    loss_notified: bool,
    vpn: Option<String>,

    wifi: Option<wifi::WifiInfo>,
    last_profile: Option<String>,
    is_admin: bool,

    started: DateTime<Local>,
    started_instant: Instant,
    downtime: Duration,
    recoveries: u32,
    pub events: VecDeque<Event>,
    pub outages: VecDeque<Outage>,
    pub samples: VecDeque<(i64, Option<u32>)>,
    log_path: PathBuf,
}

fn fmt_dur(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
    }
}

impl Watchdog {
    pub fn new(rx: Receiver<Cmd>, publish: Box<dyn Fn(Snapshot) + Send>) -> Self {
        let (cfg, stamp, cfg_err) = config::load();
        let dir = config::data_dir();
        let last_profile = std::fs::read_to_string(dir.join("last_wifi.txt")).ok().map(|s| s.trim().to_string());
        let mut w = Watchdog {
            cfg,
            cfg_stamp: stamp,
            rx,
            publish,
            phase: Phase::Healthy,
            last: None,
            last_check: None,
            first_fail: None,
            outage_start_instant: None,
            attempts: 0,
            next_check: Instant::now(),
            next_revive: None,
            reviving: false,
            captive_notified: false,
            vpn_wait_until: None,
            loss_notified: false,
            vpn: None,
            wifi: None,
            last_profile: last_profile.filter(|s| !s.is_empty()),
            is_admin: sys::is_admin(),
            started: Local::now(),
            started_instant: Instant::now(),
            downtime: Duration::ZERO,
            recoveries: 0,
            events: VecDeque::new(),
            outages: VecDeque::new(),
            samples: VecDeque::new(),
            log_path: dir.join("lifeline.log"),
        };
        let admin_note = match (w.is_admin, cfg!(windows)) {
            (true, true) => " as administrator",
            (true, false) => " as root",
            _ => "",
        };
        w.event("info", format!("Lifeline started{admin_note}. Checking every {}s.", w.cfg.check_interval_secs));
        if let Some(e) = cfg_err {
            w.event("warn", e);
        }
        w
    }

    // ---- bookkeeping --------------------------------------------------------

    fn event(&mut self, level: &'static str, text: String) {
        let at = Local::now();
        if let Ok(meta) = std::fs::metadata(&self.log_path) {
            if meta.len() > 1_000_000 {
                let _ = std::fs::rename(&self.log_path, self.log_path.with_extension("old.log"));
            }
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.log_path) {
            let _ = writeln!(f, "{} [{}] {}", at.format("%Y-%m-%d %H:%M:%S"), level.to_uppercase(), text);
        }
        // On Linux, stdout goes to the systemd journal.
        #[cfg(not(windows))]
        println!("[{}] {}", level.to_uppercase(), text);
        self.events.push_front(Event { at, level, text });
        self.events.truncate(300);
    }

    fn current_outage(&self) -> Option<Duration> {
        self.outage_start_instant.map(|s| s.elapsed())
    }

    pub fn uptime_pct(&self) -> f64 {
        let total = self.started_instant.elapsed().as_secs_f64().max(1.0);
        let down = (self.downtime + self.current_outage().unwrap_or_default()).as_secs_f64();
        (100.0 * (1.0 - down / total)).clamp(0.0, 100.0)
    }

    fn mood(&self) -> Mood {
        if self.phase == Phase::Paused {
            return Mood::Paused;
        }
        if self.reviving {
            return Mood::Reviving;
        }
        if self.phase == Phase::Down && self.vpn_wait_until.is_some() {
            return Mood::Limited;
        }
        match (&self.phase, self.last.as_ref().map(|r| &r.health)) {
            (_, None) => Mood::Starting,
            (Phase::Down, _) => Mood::Offline,
            (_, Some(Health::Online)) => Mood::Online,
            (_, Some(Health::Limited(_))) => Mood::Limited,
            (_, Some(Health::Offline)) => Mood::Offline,
        }
    }

    fn snapshot(&self) -> Snapshot {
        let mood = self.mood();
        let headline = match mood {
            Mood::Starting => "Starting up…".to_string(),
            Mood::Paused => "Paused".to_string(),
            Mood::Reviving => format!("Reviving Wi-Fi (attempt {})…", self.attempts),
            Mood::Offline => match (self.current_outage(), self.next_revive) {
                (Some(d), Some(n)) => format!(
                    "Offline {} · retry in {}s",
                    fmt_dur(d),
                    n.saturating_duration_since(Instant::now()).as_secs()
                ),
                (Some(d), None) => format!("Offline {}", fmt_dur(d)),
                _ => "Connection looks down, re-checking…".to_string(),
            },
            Mood::Limited if self.vpn_wait_until.is_some() => format!(
                "Waiting for {} · {}s",
                self.vpn.as_deref().unwrap_or("the VPN"),
                self.vpn_wait_until.map_or(0, |t| t.saturating_duration_since(Instant::now()).as_secs())
            ),
            Mood::Limited => match self.last.as_ref().map(|r| &r.health) {
                Some(Health::Limited(why)) => format!("Limited: {why}"),
                _ => "Limited".to_string(),
            },
            Mood::Online => {
                let ms = self.last.as_ref().and_then(|r| r.latency_ms).map(|m| format!(" · {m} ms")).unwrap_or_default();
                let ts = match self.last.as_ref().and_then(|r| r.tailscale_ok) {
                    Some(false) => " · Tailscale unreachable",
                    _ => "",
                };
                if matches!(self.phase, Phase::Suspect(_)) {
                    "Hiccup detected, double-checking…".to_string()
                } else {
                    format!("Online{ms}{ts}")
                }
            }
        };
        let wifi = match &self.wifi {
            Some(w) if w.connected => format!("Wi-Fi: {}", w.ssid.clone().unwrap_or_else(|| "connected".into())),
            Some(w) => format!("Wi-Fi: not connected ({})", if w.alias.is_empty() { &w.description } else { &w.alias }),
            None => "Wi-Fi: no adapter found".to_string(),
        };
        let last_check = match self.last_check {
            Some(t) => format!("Last check: {}", t.format("%H:%M:%S")),
            None => "Last check: —".to_string(),
        };
        let stats = format!(
            "Uptime {:.2}% · {} recover{}",
            self.uptime_pct(),
            self.recoveries,
            if self.recoveries == 1 { "y" } else { "ies" }
        );
        let json = self.state_json(mood, &headline);
        Snapshot { mood, headline, wifi, last_check, stats, json }
    }

    /// Everything the app window shows. Field names match `State` in
    /// ui/src/lib/bridge.ts.
    fn state_json(&self, mood: Mood, headline: &str) -> String {
        let mood_s = match mood {
            Mood::Starting => "starting",
            Mood::Online => "online",
            Mood::Limited => "limited",
            Mood::Offline => "offline",
            Mood::Reviving => "reviving",
            Mood::Paused => "paused",
        };
        let detail = match (mood, self.last.as_ref().map(|r| &r.health)) {
            (Mood::Paused, _) => "Monitoring is paused. Lifeline won't touch your Wi-Fi.".to_string(),
            (Mood::Reviving, _) => "Switching Wi-Fi off and on, then waiting for the network".to_string(),
            (Mood::Limited, _) if self.vpn_wait_until.is_some() => {
                "Wi-Fi is connected but the VPN isn't passing traffic yet. Lifeline leaves Wi-Fi alone while it reconnects."
                    .to_string()
            }
            (_, Some(Health::Online)) => "Every check passing".to_string(),
            (_, Some(Health::Limited(why))) => why.clone(),
            (_, Some(Health::Offline)) => "Internet unreachable".to_string(),
            (_, None) => "Running the first check…".to_string(),
        };
        let wifi = self.wifi.as_ref().map(|w| {
            json!({ "ssid": w.ssid, "adapter": w.description, "alias": w.alias, "connected": w.connected })
        });
        let samples: Vec<_> = self.samples.iter().map(|(t, ms)| json!({ "t": t, "ms": ms })).collect();
        let outages: Vec<_> = self
            .outages
            .iter()
            .map(|o| json!({ "start": o.start.timestamp_millis(), "end": o.end.map(|e| e.timestamp_millis()), "attempts": if o.end.is_none() { self.attempts } else { o.attempts } }))
            .collect();
        let events: Vec<_> = self
            .events
            .iter()
            .take(200)
            .map(|e| json!({ "t": e.at.timestamp_millis(), "level": e.level, "text": e.text }))
            .collect();
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "mood": mood_s,
            "headline": headline,
            "detail": detail,
            "latencyMs": self.last.as_ref().filter(|r| !r.needs_recovery()).and_then(|r| r.latency_ms),
            "tailscaleOk": self.last.as_ref().and_then(|r| r.tailscale_ok),
            "wifi": wifi,
            "uptimePct": (self.uptime_pct() * 100.0).round() / 100.0,
            "recoveries": self.recoveries,
            "attempts": self.attempts,
            "outageSecs": self.current_outage().map(|d| d.as_secs()),
            "nextRetrySecs": self.next_revive.map(|n| n.saturating_duration_since(Instant::now()).as_secs()),
            "startedAt": self.started.timestamp_millis(),
            "lastCheck": self.last_check.map(|t| t.timestamp_millis()),
            "samples": samples,
            "outages": outages,
            "events": events,
            "settings": self.cfg,
            "autostart": sys::autostart_enabled(),
            "platform": if cfg!(windows) { "windows" } else { "linux" },
            "host": hostname(),
            "dataDir": config::data_dir().display().to_string(),
            "admin": self.is_admin,
            "vpn": self.vpn,
            "vpnWaitSecs": self.vpn_wait_until.map(|t| t.saturating_duration_since(Instant::now()).as_secs()),
        })
        .to_string()
    }

    fn publish(&mut self) {
        (self.publish)(self.snapshot());
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn last_json(&self) -> String {
        self.snapshot().json
    }

    // ---- main loop ----------------------------------------------------------

    pub fn run(mut self) {
        self.publish();
        loop {
            // Wake at least every second while offline so the countdown in
            // the tooltip stays fresh.
            let mut wait = self.next_check.saturating_duration_since(Instant::now());
            if self.phase == Phase::Down {
                wait = wait.min(Duration::from_secs(1));
            }
            match self.rx.recv_timeout(wait) {
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {
                    if Instant::now() >= self.next_check {
                        self.tick();
                    } else {
                        self.publish();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::CheckNow => {
                if self.phase != Phase::Paused {
                    self.next_check = Instant::now();
                }
            }
            Cmd::ReviveNow => {
                self.event("info", "Manual Wi-Fi revive requested.".into());
                if self.phase == Phase::Paused {
                    self.phase = Phase::Healthy;
                }
                self.revive();
            }
            Cmd::SetPaused(true) => {
                self.phase = Phase::Paused;
                self.reset_outage(false);
                self.event("info", "Monitoring paused.".into());
                self.next_check = Instant::now() + Duration::from_secs(86400 * 365);
                self.publish();
            }
            Cmd::SetPaused(false) => {
                self.phase = Phase::Healthy;
                self.event("info", "Monitoring resumed.".into());
                self.next_check = Instant::now();
            }
            Cmd::NetChanged => {
                // Windows sends these in bursts: check shortly after the burst.
                if self.phase != Phase::Paused && !self.reviving {
                    let soon = Instant::now() + Duration::from_millis(1500);
                    if soon < self.next_check {
                        self.next_check = soon;
                    }
                }
            }
            Cmd::Refresh => self.publish(),
            Cmd::SaveSettings(v) => {
                match config::save_partial(&v) {
                    Ok(()) => self.reload_config(),
                    Err(e) => self.event("warn", format!("Could not save settings: {e}")),
                }
                self.publish();
            }
        }
    }

    fn reload_config(&mut self) {
        if let Some((cfg, stamp, err)) = config::reload_if_changed(self.cfg_stamp) {
            self.cfg = cfg;
            self.cfg_stamp = stamp;
            match err {
                Some(e) => self.event("warn", e),
                None => self.event("info", "Settings reloaded.".into()),
            }
        }
    }

    fn observe(&mut self) -> Report {
        let r = probe::check(&self.cfg);
        self.wifi = wifi::primary();
        let vpn = vpn::active();
        if vpn != self.vpn {
            match (&self.vpn, &vpn) {
                (_, Some(v)) => self.event("info", format!("VPN detected: {v}.")),
                (Some(v), None) => self.event("info", format!("VPN {v} is off.")),
                _ => {}
            }
            self.vpn = vpn;
        }
        if let Some(w) = &self.wifi {
            if w.connected && !r.needs_recovery() {
                if let Some(p) = &w.profile {
                    if self.last_profile.as_ref() != Some(p) {
                        self.last_profile = Some(p.clone());
                        let _ = std::fs::write(config::data_dir().join("last_wifi.txt"), p);
                    }
                }
            }
        }
        self.last_check = Some(Local::now());
        self.samples.push_back((Local::now().timestamp_millis(), if r.needs_recovery() { None } else { r.latency_ms }));
        while self.samples.len() > 240 {
            self.samples.pop_front();
        }
        self.last = Some(r.clone());
        r
    }

    pub fn tick(&mut self) {
        self.reload_config();
        let r = self.observe();
        let now = Instant::now();

        if !r.needs_recovery() {
            if r.captive_portal && !self.captive_notified {
                self.captive_notified = true;
                self.event("warn", "This network wants you to sign in (captive portal).".into());
                if self.cfg.notifications {
                    sys::notify("Wi-Fi needs a sign-in", "This network is showing a login page. Open a browser to continue.");
                }
            } else if !r.captive_portal {
                self.captive_notified = false;
            }
            if self.phase != Phase::Healthy {
                self.on_recovered();
            }
            self.next_check = now + Duration::from_secs(self.cfg.check_interval_secs);
            self.publish();
            return;
        }

        match self.phase {
            Phase::Healthy | Phase::Suspect(_) => {
                let n = if let Phase::Suspect(n) = self.phase { n + 1 } else { 1 };
                if n == 1 {
                    self.first_fail = Some(Local::now());
                }
                if n >= self.cfg.failures_before_recovery {
                    self.begin_outage(&r);
                } else {
                    self.phase = Phase::Suspect(n);
                    self.event("warn", format!("Check failed ({}). Re-checking in a few seconds.", describe(&r)));
                    self.next_check = now + Duration::from_secs(4);
                    self.publish();
                }
            }
            Phase::Down => {
                if let Some(until) = self.vpn_wait_until {
                    if !self.vpn_hold() {
                        self.vpn_wait_until = None;
                        self.next_revive = None;
                        let why = if self.vpn.is_none() { "The VPN is off" } else { "Wi-Fi itself disconnected" };
                        self.event("warn", format!("{why} and the internet is still down. Reviving Wi-Fi."));
                        self.announce_loss();
                    } else if now < until {
                        self.next_check = (now + Duration::from_secs(5)).min(until);
                        self.publish();
                        return;
                    } else {
                        self.vpn_wait_until = None;
                        let v = self.vpn.clone().unwrap_or_default();
                        self.event("bad", format!("{v} didn't get the connection back in time. Reviving Wi-Fi."));
                        self.announce_loss();
                    }
                }
                if self.next_revive.is_none_or(|t| now >= t) {
                    self.revive();
                } else {
                    self.next_check = self.next_revive.unwrap();
                    self.publish();
                }
            }
            Phase::Paused => {}
        }
    }

    fn begin_outage(&mut self, r: &Report) {
        self.phase = Phase::Down;
        self.outage_start_instant = Some(Instant::now());
        let start = self.first_fail.unwrap_or_else(Local::now);
        self.outages.push_front(Outage { start, end: None, attempts: 0 });
        self.outages.truncate(100);
        if self.vpn_hold() {
            // Wi-Fi is still connected and a VPN is on: most likely the VPN is
            // reconnecting (or its kill switch is blocking traffic until it
            // does). Switching Wi-Fi off now would only break that.
            let grace = self.cfg.vpn_grace_secs;
            let v = self.vpn.clone().unwrap_or_default();
            self.event(
                "warn",
                format!("Connection lost ({}) while {v} is on and Wi-Fi is still connected. Giving the VPN {grace}s to reconnect before touching Wi-Fi.", describe(r)),
            );
            let until = Instant::now() + Duration::from_secs(grace);
            self.vpn_wait_until = Some(until);
            self.next_revive = Some(until);
            self.next_check = Instant::now() + Duration::from_secs(5);
            self.publish();
            return;
        }
        self.event("bad", format!("Connection lost ({}). Starting Wi-Fi revival.", describe(r)));
        self.announce_loss();
        self.revive();
    }

    /// True when a VPN is on and Wi-Fi is associated, so a failed check most
    /// likely means the VPN is (re)connecting rather than Wi-Fi being down.
    fn vpn_hold(&self) -> bool {
        self.cfg.vpn_grace_secs > 0 && self.vpn.is_some() && self.wifi.as_ref().is_some_and(|w| w.connected)
    }

    fn announce_loss(&mut self) {
        if self.cfg.notifications && !self.loss_notified {
            self.loss_notified = true;
            sys::notify(
                "Connection lost",
                &format!("Lifeline is reviving Wi-Fi, retrying every {}s.", self.cfg.retry_interval_secs),
            );
        }
    }

    fn reset_outage(&mut self, recovered: bool) {
        if let Some(d) = self.current_outage() {
            self.downtime += d;
        }
        if let Some(o) = self.outages.front_mut() {
            if o.end.is_none() {
                o.end = Some(Local::now());
                o.attempts = self.attempts;
            }
        }
        if recovered && self.attempts > 0 {
            self.recoveries += 1;
        }
        self.outage_start_instant = None;
        self.first_fail = None;
        self.attempts = 0;
        self.next_revive = None;
        self.vpn_wait_until = None;
        self.loss_notified = false;
    }

    fn on_recovered(&mut self) {
        let was_down = self.phase == Phase::Down;
        let dur = self.current_outage();
        let attempts = self.attempts;
        let announced = std::mem::take(&mut self.loss_notified);
        self.reset_outage(true);
        self.phase = Phase::Healthy;
        if was_down {
            let d = dur.map(fmt_dur).unwrap_or_default();
            if attempts == 0 && self.vpn.is_some() {
                self.event("ok", format!("Back online after {d}: the VPN reconnected on its own, Wi-Fi was left alone."));
            } else {
                self.event("ok", format!("Back online after {d} ({attempts} revive attempt{}).", if attempts == 1 { "" } else { "s" }));
            }
            if self.cfg.notifications && announced {
                sys::notify("Back online", &format!("Connection restored after {d}. Tailscale should reconnect in a moment."));
            }
        } else {
            self.event("ok", "False alarm: connection is fine.".into());
        }
    }

    /// One revive attempt: switch Wi-Fi off and on, reconnect, and wait for the
    /// connection to come back.
    fn revive(&mut self) {
        let attempt_start = Instant::now();
        self.vpn_wait_until = None;
        self.attempts += 1;
        let n = self.attempts;
        self.reviving = true;
        self.publish();

        let info = wifi::primary();
        match &info {
            None => self.event("bad", format!("Attempt {n}: no Wi-Fi adapter found, nothing to revive.")),
            Some(w) => {
                let every = self.cfg.adapter_reset_every;
                let heavy = every > 0 && n % every == 0;
                let mut done = false;
                if heavy && self.is_admin && !w.alias.is_empty() {
                    match wifi::restart_adapter(&w.alias, Duration::from_secs(4)) {
                        Ok(()) => {
                            self.event("info", format!("Attempt {n}: restarted the \"{}\" adapter.", w.alias));
                            done = true;
                        }
                        Err(e) => self.event("warn", format!("Attempt {n}: adapter restart failed: {e}")),
                    }
                }
                if !done {
                    match wifi::toggle_radio(Duration::from_secs(3)) {
                        Ok(()) => self.event("info", format!("Attempt {n}: switched Wi-Fi off and back on.")),
                        Err(e) => {
                            self.event("warn", format!("Attempt {n}: radio toggle unavailable ({e}), reconnecting instead."));
                            let _ = wifi::disconnect(&w.id);
                            std::thread::sleep(Duration::from_secs(2));
                        }
                    }
                }
            }
        }

        // Give Windows a moment, then reconnect explicitly to the last good
        // network, and keep checking until settle_secs runs out.
        let settle = Duration::from_secs(self.cfg.settle_secs);
        let mut nudged = 0;
        let mut back = false;
        std::thread::sleep(Duration::from_secs(3));
        while attempt_start.elapsed() < settle + Duration::from_secs(8) {
            if let Some(cur) = wifi::primary() {
                if !cur.connected && nudged < 2 {
                    if let Some(p) = self.last_profile.clone() {
                        if wifi::connect_profile(&cur.id, &p).is_ok() && nudged == 0 {
                            self.event("info", format!("Asked Windows to reconnect to \"{p}\"."));
                        }
                        nudged += 1;
                    }
                }
            }
            let r = self.observe();
            if !r.needs_recovery() {
                back = true;
                break;
            }
            self.publish();
            std::thread::sleep(Duration::from_millis(2500));
        }

        if wifi::radio_is_off() {
            wifi::ensure_radio_on();
        }
        self.reviving = false;

        if back {
            if self.phase != Phase::Down {
                // Manual revive while healthy.
                self.event("ok", "Wi-Fi revived, connection is up.".into());
                self.attempts = 0;
            } else {
                self.on_recovered();
            }
            self.next_check = Instant::now() + Duration::from_secs(self.cfg.check_interval_secs);
        } else {
            if self.phase != Phase::Down {
                self.phase = Phase::Down;
                self.outage_start_instant.get_or_insert_with(Instant::now);
                if self.outages.front().is_none_or(|o| o.end.is_some()) {
                    self.outages.push_front(Outage { start: Local::now(), end: None, attempts: 0 });
                }
            }
            let retry = Duration::from_secs(self.cfg.retry_interval_secs);
            let next = (attempt_start + retry).max(Instant::now() + Duration::from_secs(2));
            self.next_revive = Some(next);
            self.next_check = next;
            if let Some(o) = self.outages.front_mut() {
                o.attempts = self.attempts;
            }
            if self.vpn_hold() {
                // Wi-Fi is back; the VPN now has to rebuild its tunnel. Don't
                // switch Wi-Fi off again in the middle of that.
                let until = next.max(Instant::now() + Duration::from_secs(self.cfg.vpn_grace_secs));
                self.vpn_wait_until = Some(until);
                self.next_revive = Some(until);
                self.next_check = Instant::now() + Duration::from_secs(5);
                let v = self.vpn.clone().unwrap_or_default();
                self.event(
                    "warn",
                    format!("Attempt {n}: Wi-Fi is back, waiting up to {}s for {v} to reconnect.", until.saturating_duration_since(Instant::now()).as_secs()),
                );
            } else {
                self.event("bad", format!("Attempt {n}: still offline. Next try in {}s.", next.saturating_duration_since(Instant::now()).as_secs()));
            }
        }
        // Drop network-change events caused by our own toggling.
        while let Ok(cmd) = self.rx.try_recv() {
            if !matches!(cmd, Cmd::NetChanged) {
                self.handle(cmd);
            }
        }
        self.publish();
    }
}

fn hostname() -> String {
    #[cfg(windows)]
    let h = std::env::var("COMPUTERNAME").unwrap_or_default();
    #[cfg(not(windows))]
    let h = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    h.trim().to_string()
}

fn describe(r: &Report) -> String {
    match &r.health {
        Health::Offline => "internet unreachable".into(),
        Health::Limited(why) => why.clone(),
        Health::Online => "ok".into(),
    }
}
