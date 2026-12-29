//! The watchdog loop: checks the connection, decides when it is really down,
//! and revives Wi-Fi until it is back.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local};

use crate::config::{self, Config};
use crate::forensics::{self, plat, Cause, Facts, Gap, Power};
use crate::probe::{self, Health, Report};
use crate::tailscale::{self, Fix, State as Ts};
use crate::update;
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
    pub tailscale: String,
    pub last_check: String,
    pub stats: String,
    /// Full state for the app window, as JSON.
    pub json: String,
    /// A new version has taken over: this copy has to exit.
    pub quit: bool,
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
    /// Why it went down, worked out when it started.
    pub cause: Option<Cause>,
}

/// What's known about a problem with Tailscale on this machine while the
/// internet itself works.
#[derive(Default)]
struct TsWatch {
    /// Since when it has been bad without a break (no sleep or outage between).
    bad_since: Option<Instant>,
    /// The problem, once it lasted long enough to count.
    confirmed: Option<Ts>,
    /// When the confirmed problem started; None when all is well.
    down_at: Option<DateTime<Local>>,
    /// The problem was serious enough for a notification.
    notified: bool,
    fixes: u32,
    next_fix: Option<Instant>,
    /// Why Lifeline isn't fixing it, once said.
    held_back: Option<&'static str>,
    /// The login expiry that was already warned about.
    expiry_warned: Option<i64>,
}

/// Keeping Lifeline itself up to date.
#[derive(Default)]
struct Updates {
    /// When to look next; None = right away.
    next: Option<Instant>,
    job: Option<Receiver<Result<Option<update::Ready>, String>>>,
    /// How that's going, for the settings page.
    note: Option<String>,
    /// The last failure, so the same one is logged only once.
    failure: Option<String>,
}

/// Warn this long before Tailscale's login expires.
const EXPIRY_WARNING_DAYS: i64 = 7;

/// Whole days until Tailscale's login expires, if that's soon.
fn expires_in_days(expiry: Option<i64>, now: i64) -> Option<i64> {
    let left = expiry? - now;
    (left > 0 && left <= EXPIRY_WARNING_DAYS * 86_400_000).then_some(left / 86_400_000)
}

fn in_days(d: i64) -> String {
    match d {
        0 => "within a day".into(),
        1 => "in 1 day".into(),
        _ => format!("in {d} days"),
    }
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
    /// Disconnects reported before this were caused by Lifeline itself.
    own_toggle_until: Option<DateTime<Local>>,
    /// When the PC last woke from sleep.
    woke_at: Option<Instant>,
    /// Network and signal on the last good check.
    last_good_ssid: Option<String>,
    last_good_signal: Option<u8>,
    power: Power,
    ts: TsWatch,
    updates: Updates,
    /// A new version has taken over.
    quit: bool,
    /// Whether the router answers ping/web while things are healthy. Some
    /// (campus, mesh, ISP-managed) routers never do, and then "the router
    /// didn't answer" during an outage proves nothing.
    router_baseline: Option<(String, bool)>,
    last_beat: Option<Instant>,
    /// What happened while Lifeline wasn't running, if worth telling.
    gap: Option<Gap>,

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
            own_toggle_until: None,
            woke_at: None,
            last_good_ssid: None,
            last_good_signal: None,
            power: Power::default(),
            ts: TsWatch::default(),
            updates: Updates { next: Some(Instant::now() + update::FIRST), ..Default::default() },
            quit: false,
            router_baseline: None,
            last_beat: None,
            gap: None,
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
            (_, Some(Health::Online)) if self.ts_problem().is_some() => Mood::Limited,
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
                Some(Health::Online) if self.ts_problem().is_some() => {
                    format!("Online, but {}", self.ts_problem().map_or("", Ts::title))
                }
                _ => "Limited".to_string(),
            },
            Mood::Online => {
                let ms = self.last.as_ref().and_then(|r| r.latency_ms).map(|m| format!(" · {m} ms")).unwrap_or_default();
                let ts = self.ts.confirmed.filter(|s| *s != Ts::NotInstalled);
                let ts = ts.map(|s| format!(" · {}", s.title())).unwrap_or_default();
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
        let tailscale = format!("Tailscale: {}", self.ts_view().map_or("not checked".into(), |v| v.label.to_lowercase()));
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
        Snapshot { mood, headline, wifi, tailscale, last_check, stats, json, quit: self.quit }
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
            (_, Some(Health::Online)) => match self.ts_view().filter(|v| v.level != "ok" && self.ts.confirmed != Some(Ts::NotInstalled)) {
                Some(v) => v.detail,
                None => "Every check passing".to_string(),
            },
            (_, Some(Health::Limited(why))) => why.clone(),
            (Mood::Offline | Mood::Limited, _) if self.current_cause().is_some() => {
                self.current_cause().map(|c| c.title.clone()).unwrap_or_default()
            }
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
            .map(|o| json!({ "start": o.start.timestamp_millis(), "end": o.end.map(|e| e.timestamp_millis()), "attempts": if o.end.is_none() { self.attempts } else { o.attempts }, "cause": o.cause }))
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
            "tailscale": self.ts_view().map(|v| json!({ "level": v.level, "label": v.label, "detail": v.detail })),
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
            "updateNote": self.updates.note,
            "platform": if cfg!(windows) { "windows" } else { "linux" },
            "host": hostname(),
            "dataDir": config::data_dir().display().to_string(),
            "admin": self.is_admin,
            "vpn": self.vpn,
            "lastSession": self.gap,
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
        self.explain_previous_session();
        if let Some((from, to)) = update::finish() {
            self.on_updated(from, to);
        }
        plat::watch_disconnects();
        self.publish();
        loop {
            // Wake at least every second while offline so the countdown in
            // the tooltip stays fresh.
            let mut wait = self.next_check.saturating_duration_since(Instant::now());
            if self.phase == Phase::Down {
                wait = wait.min(Duration::from_secs(1));
            }
            let before = SystemTime::now();
            let res = self.rx.recv_timeout(wait);
            // The process doesn't run while the PC sleeps, so a wait that took
            // far longer on the wall clock than asked for means it slept.
            let took = SystemTime::now().duration_since(before).unwrap_or_default();
            if took > wait + Duration::from_secs(45) {
                self.on_wake(took.saturating_sub(wait));
            }
            match res {
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {
                    if Instant::now() >= self.next_check {
                        self.tick();
                        if self.quit {
                            return;
                        }
                    } else {
                        self.publish();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn on_wake(&mut self, slept: Duration) {
        let from = Local::now() - chrono::Duration::from_std(slept).unwrap_or_default();
        self.event("info", format!("PC was asleep for {} (since {}).", fmt_dur(slept), from.format("%H:%M")));
        self.woke_at = Some(Instant::now());
        self.ts.bad_since = None;
        // Give Wi-Fi a moment to come back by itself before judging.
        self.next_check = Instant::now() + Duration::from_secs(5);
        if self.phase == Phase::Down && !self.reviving {
            self.next_revive = Some(Instant::now() + Duration::from_secs(20));
        }
    }

    fn woke_recently(&self, within: Duration) -> bool {
        self.woke_at.is_some_and(|w| w.elapsed() < within)
    }

    /// If Lifeline didn't exit cleanly last time, work out what happened
    /// in between (shutdown, crash, flat battery...) and log it.
    fn explain_previous_session(&mut self) {
        let Some(hb) = forensics::read_heartbeat() else {
            forensics::beat(plat::power(), false);
            return;
        };
        let now = Local::now().timestamp_millis();
        let events = if hb.clean { Vec::new() } else { plat::system_events(hb.t - 120_000) };
        if let Some(g) = forensics::explain_gap(&hb, now, plat::boot_time_ms(), &events) {
            let away = fmt_dur(Duration::from_millis((g.to - g.from).max(0) as u64));
            self.event(g.level, format!("While Lifeline wasn't running ({away}): {}.", g.cause.title));
            self.event("info", format!("Why: {}.", g.cause.evidence.join("; ")));
            self.gap = Some(g);
        }
        forensics::beat(plat::power(), false);
    }

    /// Once per router, while online: does it answer at all?
    fn learn_router(&mut self) {
        let Some(w) = self.wifi.as_ref().filter(|w| w.connected) else { return };
        let dev = if w.alias.is_empty() { w.description.clone() } else { w.alias.clone() };
        let Some(gw) = plat::link(&dev).gateway else { return };
        if self.router_baseline.as_ref().is_some_and(|(g, _)| *g == gw) {
            return;
        }
        let alive = plat::gateway_alive(&gw);
        self.router_baseline = Some((gw, alive));
    }

    fn current_cause(&self) -> Option<&Cause> {
        self.outages.front().filter(|o| o.end.is_none()).and_then(|o| o.cause.as_ref())
    }

    /// Gathers the evidence for an outage that just started. Must run before
    /// Lifeline touches Wi-Fi.
    fn gather_facts(&self, r: &Report) -> Facts {
        let radio = plat::radio();
        let w = self.wifi.as_ref();
        let dev = w.map(|w| if w.alias.is_empty() { w.description.clone() } else { w.alias.clone() }).unwrap_or_default();
        let connected = w.is_some_and(|w| w.connected);
        let link = if connected { plat::link(&dev) } else { Default::default() };
        let gateway_alive = match (&link.gateway, connected) {
            (Some(g), true) => match &self.router_baseline {
                Some((bg, false)) if bg == g => None, // never answers anyway
                _ => Some(plat::gateway_alive(g)),
            },
            _ => None,
        };
        let disconnect = plat::last_disconnect(&dev, Duration::from_secs(180))
            .filter(|d| self.own_toggle_until.is_none_or(|t| d.at > t));
        Facts {
            radio,
            adapter_present: w.is_some(),
            wifi_connected: connected,
            ssid: w.and_then(|w| w.ssid.clone()),
            last_ssid: self.last_good_ssid.clone(),
            last_signal: self.last_good_signal,
            disconnect,
            link,
            gateway_alive,
            dns_only: matches!(&r.health, Health::Limited(why) if why.contains("DNS")),
            vpn: self.vpn.clone(),
            woke_secs_ago: self.woke_at.map(|w| w.elapsed().as_secs()).filter(|&s| s <= 120),
            power: self.power,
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
                self.ts.bad_since = None;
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
        if self.last_beat.is_none_or(|t| t.elapsed() >= Duration::from_secs(10)) {
            self.power = plat::power();
            forensics::beat(self.power, false);
            self.last_beat = Some(Instant::now());
        }
        if let Some(w) = &self.wifi {
            if w.connected && !r.needs_recovery() {
                self.last_good_ssid = w.ssid.clone();
                self.last_good_signal = w.signal;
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
            self.learn_router();
            self.next_check = now + Duration::from_secs(self.cfg.check_interval_secs);
            self.watch_tailscale(&r);
            if r.health == Health::Online {
                self.auto_update();
            }
            self.publish();
            return;
        }
        // Without internet Tailscale can't work either: that isn't its fault.
        self.ts.bad_since = None;

        match self.phase {
            Phase::Healthy | Phase::Suspect(_) => {
                let n = if let Phase::Suspect(n) = self.phase { n + 1 } else { 1 };
                if n == 1 {
                    self.first_fail = Some(Local::now());
                }
                if n >= self.cfg.failures_before_recovery && self.woke_recently(Duration::from_secs(40)) {
                    // Just woke up: Wi-Fi is usually still reconnecting.
                    self.phase = Phase::Suspect(n);
                    self.next_check = now + Duration::from_secs(5);
                    self.publish();
                } else if n >= self.cfg.failures_before_recovery {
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

    // ---- Tailscale on this machine --------------------------------------------

    /// A confirmed Tailscale problem that deserves attention (not something
    /// the user chose, like turning it off).
    fn ts_problem(&self) -> Option<Ts> {
        self.ts.confirmed.filter(|s| !s.is_choice())
    }

    /// Tailscale as the dashboard, the tray menu and `lifeline status` show it.
    fn ts_view(&self) -> Option<TsView> {
        let r = self.last.as_ref().filter(|_| self.cfg.check_tailscale)?;
        let view = |level, label: &str, detail: String| Some(TsView { level, label: label.into(), detail });
        let Some(st) = &r.tailscale else {
            return view("bad", "No internet", "Tailscale can't connect until the internet is back.".into());
        };
        if st.state == Ts::Connected {
            return match expires_in_days(st.key_expiry, Local::now().timestamp_millis()) {
                Some(d) => view(
                    "warn",
                    &format!("Expires {}", in_days(d)),
                    format!("Tailscale's login expires {}. {EXPIRY_ADVICE}", in_days(d)),
                ),
                None => view("ok", st.state.label(), st.state.advice().into()),
            };
        }
        if st.state.is_choice() {
            return view("off", st.state.label(), st.state.advice().into());
        }
        if self.ts.confirmed.is_none() {
            let label = if st.state == Ts::Offline { "Connecting…" } else { st.state.label() };
            return view("warn", label, "Tailscale isn't connected yet. Giving it a moment.".into());
        }
        view("bad", st.state.label(), self.ts_explain(st.state, r))
    }

    /// Why Tailscale is down, as far as Lifeline can tell.
    fn ts_explain(&self, s: Ts, r: &Report) -> String {
        if s == Ts::Offline && r.tailscale_servers == Some(false) {
            return "The internet works, but this network doesn't let Tailscale reach its servers.".into();
        }
        s.advice().into()
    }

    /// Runs after every check that found the internet working.
    fn watch_tailscale(&mut self, r: &Report) {
        let Some(st) = &r.tailscale else {
            // Switched off, or a sign-in page is in the way.
            self.ts.bad_since = None;
            if !self.cfg.check_tailscale {
                self.ts = TsWatch::default();
            }
            return;
        };
        if st.state == Ts::Connected {
            self.on_tailscale_ok(st.key_expiry);
            return;
        }
        let bad_for = self.ts.bad_since.get_or_insert_with(Instant::now).elapsed();
        if bad_for >= st.state.grace() && self.ts.confirmed != Some(st.state) {
            self.confirm_tailscale(st, r);
        }
        if self.ts.confirmed == Some(st.state) {
            self.fix_tailscale(st.state, r, bad_for);
        } else {
            // Look again soon, to know for sure.
            let soon = Instant::now() + st.state.grace().saturating_sub(bad_for).clamp(Duration::from_secs(5), Duration::from_secs(15));
            self.next_check = self.next_check.min(soon);
        }
    }

    fn on_tailscale_ok(&mut self, key_expiry: Option<i64>) {
        let was = std::mem::take(&mut self.ts);
        self.ts.expiry_warned = was.expiry_warned;
        if was.next_fix.is_some_and(|t| Instant::now() < t) {
            // If it keeps falling over, don't start counting from scratch.
            (self.ts.fixes, self.ts.next_fix) = (was.fixes, was.next_fix);
        }
        if let Some(at) = was.down_at {
            let d = fmt_dur((Local::now() - at).to_std().unwrap_or_default());
            self.event("ok", format!("Tailscale is connected again after {d}."));
            if self.cfg.notifications && was.notified {
                sys::notify("Tailscale is back", &format!("Connected again after {d}. Other devices can reach this one."));
            }
        }
        if let Some(d) = expires_in_days(key_expiry, Local::now().timestamp_millis()) {
            if self.ts.expiry_warned != key_expiry {
                self.ts.expiry_warned = key_expiry;
                let title = format!("Tailscale's login expires {}", in_days(d));
                self.event("warn", format!("{title}. {EXPIRY_ADVICE}"));
                if self.cfg.notifications {
                    sys::notify(&title, EXPIRY_ADVICE);
                }
            }
        }
    }

    fn confirm_tailscale(&mut self, st: &tailscale::Status, r: &Report) {
        let s = st.state;
        self.ts.confirmed = Some(s);
        if s == Ts::NotInstalled {
            return; // nothing to watch, and nothing to log on every start
        }
        let bad_for = self.ts.bad_since.map(|t| t.elapsed()).unwrap_or_default();
        self.ts.down_at.get_or_insert_with(|| Local::now() - bad_for);
        let why = self.ts_explain(s, r);
        if s.is_choice() {
            self.event("info", format!("{}. {why}", s.title()));
            return;
        }
        self.event("bad", format!("Online, but {}. {why}", s.title()));
        if s == Ts::Offline && !st.health.is_empty() {
            self.event("info", format!("Tailscale says: {}", st.health.join(" ")));
        }
        if self.cfg.notifications {
            self.ts.notified = true;
            sys::notify(s.title(), &why);
        }
    }

    /// Starts Tailscale's service if it stopped, or restarts it if it's stuck,
    /// where that helps and can't make things worse.
    fn fix_tailscale(&mut self, s: Ts, r: &Report, bad_for: Duration) {
        let Some((fix, after)) = s.fix() else { return };
        if !self.cfg.fix_tailscale || bad_for < after || self.ts.next_fix.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let no = if !tailscale::can_apply(fix, self.is_admin) {
            Some(match (fix, cfg!(windows)) {
                (Fix::Restart, true) => "Restarting Tailscale's service needs administrator rights, which Lifeline doesn't have. Restart it in Services, or run Lifeline as administrator.",
                _ => "Fixing Tailscale's service needs root, which Lifeline doesn't have.",
            })
        } else if s != Ts::Offline {
            None
        } else if r.tailscale_servers != Some(true) || !tailscale::servers_answer(Duration::from_millis(self.cfg.probe_timeout_ms)) {
            Some("Not restarting Tailscale: its servers don't answer, so a restart wouldn't help.")
        } else if tailscale::in_use() {
            Some("Not restarting Tailscale: another device is still connected through it.")
        } else {
            None
        };
        if let Some(why) = no {
            if self.ts.held_back != Some(why) {
                self.ts.held_back = Some(why);
                self.event("warn", why.into());
            }
            self.ts.next_fix = Some(Instant::now() + Duration::from_secs(60));
            return;
        }

        self.ts.fixes += 1;
        let wait = tailscale::backoff(self.ts.fixes);
        let (doing, done) = match fix {
            Fix::Start => ("start", "Started"),
            Fix::Restart => ("restart", "Restarted"),
        };
        match tailscale::apply(fix) {
            Ok(()) => {
                self.event("info", format!("{done} Tailscale's service. Waiting for it to connect."));
                // Judge it afresh: it needs time to connect.
                self.ts.confirmed = None;
                self.ts.bad_since = None;
            }
            Err(e) => self.event("warn", format!("Couldn't {doing} Tailscale's service: {e}. Next try in {}.", fmt_dur(wait))),
        }
        self.ts.next_fix = Some(Instant::now() + wait);
        self.next_check = Instant::now() + Duration::from_secs(5);
    }

    // ---- updating Lifeline itself ---------------------------------------------

    /// Runs after every check that found the internet working, so an update
    /// never gets in the way of a rescue.
    fn auto_update(&mut self) {
        if !self.cfg.auto_update {
            self.updates = Updates::default();
            return;
        }
        let Some(job) = &self.updates.job else {
            if self.updates.next.is_none_or(|t| Instant::now() >= t) {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(update::fetch());
                });
                self.updates.job = Some(rx);
                self.updates.note = Some("Looking for a new version…".into());
                self.next_check = self.next_check.min(Instant::now() + Duration::from_secs(5));
            }
            return;
        };
        let result = match job.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the check stopped unexpectedly".into()),
            Ok(r) => r,
        };
        self.updates.job = None;
        match result {
            Ok(None) => {
                self.updates.next = Some(Instant::now() + update::EVERY);
                self.updates.note = Some(format!("Up to date, checked at {}", Local::now().format("%H:%M")));
                self.updates.failure = None;
            }
            Ok(Some(new)) => {
                self.event("info", format!("Updating Lifeline from {} to {}.", update::Version::current(), new.version));
                // On purpose, so the next start doesn't report a crash.
                forensics::beat(self.power, true);
                match update::install(&new) {
                    Ok(()) => self.quit = true,
                    Err(e) => self.update_failed(e),
                }
            }
            Err(e) => self.update_failed(e),
        }
    }

    fn update_failed(&mut self, e: String) {
        self.updates.next = Some(Instant::now() + update::RETRY);
        self.updates.note = Some(format!("Couldn't update: {e}"));
        if self.updates.failure.as_ref() != Some(&e) {
            self.event("warn", format!("Couldn't update Lifeline: {e}."));
            self.updates.failure = Some(e);
        }
    }

    /// The first start after an update.
    fn on_updated(&mut self, from: update::Version, to: update::Version) {
        if to != update::Version::current() {
            self.event("warn", format!("The update to {to} didn't go through. Still on {}.", env!("CARGO_PKG_VERSION")));
            return;
        }
        self.event("ok", format!("Lifeline updated itself from {from} to {to}."));
        if self.cfg.notifications {
            sys::notify("Lifeline was updated", &format!("Now on version {to}."));
        }
    }

    fn begin_outage(&mut self, r: &Report) {
        self.phase = Phase::Down;
        self.outage_start_instant = Some(Instant::now());
        let start = self.first_fail.unwrap_or_else(Local::now);
        let facts = self.gather_facts(r);
        let cause = forensics::diagnose(&facts);
        self.outages.push_front(Outage { start, end: None, attempts: 0, cause: Some(cause.clone()) });
        self.outages.truncate(100);
        self.event("info", format!("Cause: {}. {}.", cause.title, cause.evidence.join("; ")));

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
            let why = self.current_cause().map(|c| format!("{}. ", c.title)).unwrap_or_default();
            sys::notify(
                "Connection lost",
                &format!("{why}Lifeline is reviving Wi-Fi, retrying every {}s.", self.cfg.retry_interval_secs),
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
        self.own_toggle_until = Some(Local::now() + chrono::Duration::seconds(self.cfg.settle_secs as i64 + 30));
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
                    self.outages.push_front(Outage { start: Local::now(), end: None, attempts: 0, cause: None });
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

struct TsView {
    level: &'static str, // "ok" | "warn" | "bad" | "off"
    label: String,
    detail: String,
}

const EXPIRY_ADVICE: &str = "After that, other devices can't reach this machine until someone signs in on it again. Sign in again before then, or turn off key expiry for it in Tailscale's admin console.";

fn describe(r: &Report) -> String {
    match &r.health {
        Health::Offline => "internet unreachable".into(),
        Health::Limited(why) => why.clone(),
        Health::Online => "ok".into(),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::tailscale::Status;

    /// A watchdog that never notifies, never fixes and logs to a temp folder.
    fn dog() -> Watchdog {
        std::env::set_var("LIFELINE_DIR", std::env::temp_dir().join(format!("lifeline-test-{}", std::process::id())));
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut w = Watchdog::new(rx, Box::new(|_| {}));
        w.cfg = Config { notifications: false, ..Default::default() };
        w.is_admin = false;
        w
    }
    /// One check that found the internet working and Tailscale like this.
    fn see(w: &mut Watchdog, st: impl Into<Status>) {
        let r = Report {
            health: Health::Online,
            latency_ms: Some(9),
            tailscale_servers: Some(true),
            tailscale: Some(st.into()),
            captive_portal: false,
        };
        w.last = Some(r.clone());
        w.watch_tailscale(&r);
    }
    /// Pretends the current problem started earlier.
    fn ago(w: &mut Watchdog, secs: u64) {
        w.ts.bad_since = Some(Instant::now() - Duration::from_secs(secs));
    }
    fn logged(w: &Watchdog, text: &str) -> usize {
        w.events.iter().filter(|e| e.text.contains(text)).count()
    }

    #[test]
    fn online_but_off_the_tailnet_is_reported_once() {
        let mut w = dog();
        see(&mut w, Ts::Connected);
        assert_eq!((w.mood(), w.ts_view().unwrap().label.as_str()), (Mood::Online, "Connected"));

        // Right after a reconnect this is normal: no alarm, but look again soon.
        w.next_check = Instant::now() + Duration::from_secs(3600);
        see(&mut w, Ts::Offline);
        assert_eq!((w.mood(), w.ts_view().unwrap().label.as_str()), (Mood::Online, "Connecting…"));
        assert!(w.next_check < Instant::now() + Duration::from_secs(20));

        ago(&mut w, 91);
        see(&mut w, Ts::Offline);
        see(&mut w, Ts::Offline);
        assert_eq!(w.mood(), Mood::Limited);
        assert_eq!(w.snapshot().headline, "Online, but Tailscale can't connect");
        assert_eq!(logged(&w, "Online, but"), 1);

        see(&mut w, Ts::Connected);
        assert_eq!((w.mood(), logged(&w, "connected again after 1m 3")), (Mood::Online, 1));
    }

    #[test]
    fn turning_it_off_is_not_an_alarm() {
        let mut w = dog();
        see(&mut w, Ts::TurnedOff);
        ago(&mut w, 11);
        see(&mut w, Ts::TurnedOff);
        assert_eq!((w.mood(), w.ts_view().unwrap().level), (Mood::Online, "off"));
        assert_eq!(w.snapshot().headline, "Online · 9 ms · Tailscale is turned off");
        // No Tailscale at all: nothing to say.
        let mut w = dog();
        see(&mut w, Ts::NotInstalled);
        ago(&mut w, 11);
        see(&mut w, Ts::NotInstalled);
        assert_eq!(w.snapshot().headline, "Online · 9 ms");
        assert_eq!(logged(&w, "Tailscale"), 0);
    }

    #[test]
    fn sleep_and_outages_restart_the_clock() {
        let mut w = dog();
        see(&mut w, Ts::Offline);
        ago(&mut w, 600);
        w.on_wake(Duration::from_secs(600));
        see(&mut w, Ts::Offline);
        assert_eq!(w.ts.confirmed, None);
    }

    #[test]
    fn says_once_why_it_cannot_fix_it() {
        let mut w = dog();
        see(&mut w, Ts::ServiceStopped);
        for _ in 0..3 {
            ago(&mut w, 100);
            w.ts.next_fix = None;
            see(&mut w, Ts::ServiceStopped);
        }
        assert_eq!(logged(&w, "needs root"), 1);
        let mut w = dog();
        w.cfg.fix_tailscale = false;
        ago(&mut w, 100);
        see(&mut w, Ts::ServiceStopped);
        assert_eq!((logged(&w, "Online, but"), logged(&w, "needs root")), (1, 0));
    }

    #[test]
    fn warns_once_before_the_login_expires() {
        let day = 86_400_000;
        let mut w = dog();
        let mut st: Status = Ts::Connected.into();
        st.key_expiry = Some(Local::now().timestamp_millis() + 3 * day + 60_000);
        see(&mut w, st.clone());
        see(&mut w, st);
        assert_eq!(logged(&w, "expires in 3 days"), 1);
        assert_eq!(w.ts_view().unwrap().label, "Expires in 3 days");
        assert_eq!(expires_in_days(Some(8 * day), 0), None);
        assert_eq!(expires_in_days(Some(-1), 0), None);
        assert_eq!(expires_in_days(None, 0), None);
    }
}
