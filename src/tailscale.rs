//! Is Tailscale on *this* machine actually working?
//!
//! Reaching Tailscale's servers only proves that the network is fine. The
//! client on this machine can still be stopped, frozen, signed out or stuck,
//! and then the machine shows as offline to every other device even though
//! Wi-Fi is up. So Lifeline asks the client itself (`tailscale status --json`),
//! and if it doesn't answer, asks the OS about its service.
//!
//! The parsing and decisions here are shared; `plat` finds the client, and
//! queries, starts and restarts its service.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

#[cfg(target_os = "linux")]
use crate::linux::tailscale as plat;
#[cfg(windows)]
use crate::win::tailscale as plat;

/// A frozen client accepts the question and never answers it.
const CLI_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Connected: other devices can reach this one.
    Connected,
    /// The client runs, but has no connection to Tailscale's servers.
    Offline,
    /// The login (node key) expired or was revoked.
    LoginExpired,
    /// Signed out on purpose, or never signed in.
    SignedOut,
    /// Waiting for a tailnet admin to approve this device.
    NeedsApproval,
    /// "Disconnect" in the app, or `tailscale down`.
    TurnedOff,
    /// Windows: someone else signed in to this PC is using Tailscale.
    OtherUser,
    /// Windows: without "Run unattended", Tailscale goes idle whenever its
    /// tray app isn't running.
    AppClosed,
    ServiceStopped,
    /// Stopped, and not set to start by itself: somebody chose that.
    ServiceDisabled,
    /// The service runs but doesn't answer.
    NotResponding,
    NotInstalled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    Start,
    Restart,
}

impl State {
    /// Few words, for the dashboard row.
    pub fn label(self) -> &'static str {
        match self {
            State::Connected => "Connected",
            State::Offline => "Not connected",
            State::LoginExpired => "Login expired",
            State::SignedOut => "Signed out",
            State::NeedsApproval => "Needs approval",
            State::TurnedOff => "Turned off",
            State::OtherUser => "Other user",
            State::AppClosed => "App not running",
            State::ServiceStopped => "Service stopped",
            State::ServiceDisabled => "Disabled",
            State::NotResponding => "Not responding",
            State::NotInstalled => "Not installed",
        }
    }

    /// A sentence without the full stop. Always starts with "Tailscale".
    pub fn title(self) -> &'static str {
        match self {
            State::Connected => "Tailscale is connected",
            State::Offline => "Tailscale can't connect",
            State::LoginExpired => "Tailscale's login has expired",
            State::SignedOut => "Tailscale is signed out",
            State::NeedsApproval => "Tailscale is waiting for approval",
            State::TurnedOff => "Tailscale is turned off",
            State::OtherUser => "Tailscale is in use by another user",
            State::AppClosed => "Tailscale's app isn't running",
            State::ServiceStopped => "Tailscale's service has stopped",
            State::ServiceDisabled => "Tailscale's service is disabled",
            State::NotResponding => "Tailscale isn't responding",
            State::NotInstalled => "Tailscale isn't installed",
        }
    }

    /// What it means and what to do about it.
    pub fn advice(self) -> &'static str {
        let win = cfg!(windows);
        match self {
            State::Connected => "Other devices can reach this one.",
            State::Offline => "The internet works, but Tailscale on this machine has no connection to its servers, so other devices see it as offline.",
            State::LoginExpired if win => "Open Tailscale on this PC and sign in again. For a PC you can't get to, turn off key expiry for it in Tailscale's admin console.",
            State::LoginExpired => "Run `sudo tailscale up` and sign in again. For a machine you can't get to, turn off key expiry for it in Tailscale's admin console.",
            State::SignedOut if win => "Open Tailscale on this PC and sign in.",
            State::SignedOut => "Run `sudo tailscale up` to sign in.",
            State::NeedsApproval => "Approve this device in Tailscale's admin console.",
            State::TurnedOff if win => "Choose Connect in Tailscale's tray menu to turn it back on.",
            State::TurnedOff => "Run `sudo tailscale up` to turn it back on.",
            State::OtherUser => "Someone else signed in to this PC has Tailscale open.",
            State::AppClosed => "Open Tailscale to reconnect. To keep it connected without the app, turn on \"Run unattended\" in its preferences.",
            State::ServiceStopped => "Other devices see this one as offline until the service runs again.",
            State::ServiceDisabled => "It isn't set to start by itself, so Lifeline leaves it alone.",
            State::NotResponding => "Its service is running but doesn't answer. Restarting the service usually fixes that.",
            State::NotInstalled => "Lifeline couldn't find Tailscale on this machine.",
        }
    }

    /// Somebody's choice rather than a fault: shown, but no alarm.
    pub fn is_choice(self) -> bool {
        matches!(
            self,
            State::TurnedOff | State::SignedOut | State::OtherUser | State::ServiceDisabled | State::NotInstalled
        )
    }

    /// How long it has to last before it counts. Tailscale needs a moment to
    /// reconnect after Wi-Fi comes back, and stops while it updates itself.
    pub fn grace(self) -> Duration {
        Duration::from_secs(match self {
            State::Offline | State::AppClosed | State::ServiceStopped => 90,
            State::NotResponding => 60,
            _ => 10,
        })
    }

    /// What Lifeline can do about it, and how long to wait first. Restarting
    /// waits longer: a client that lost its servers often gets them back.
    pub fn fix(self) -> Option<(Fix, Duration)> {
        match self {
            State::ServiceStopped => Some((Fix::Start, self.grace())),
            State::NotResponding => Some((Fix::Restart, Duration::from_secs(180))),
            State::Offline => Some((Fix::Restart, Duration::from_secs(300))),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub state: State,
    /// What Tailscale itself says is wrong.
    pub health: Vec<String>,
    /// When this machine's login expires (unix ms), if it does.
    pub key_expiry: Option<i64>,
}

impl From<State> for Status {
    fn from(state: State) -> Self {
        Status { state, health: Vec::new(), key_expiry: None }
    }
}

/// How the `tailscale` command went.
#[derive(Clone, Debug, PartialEq)]
pub enum Cli {
    Missing,
    TimedOut,
    Failed(String),
    Answered(String),
}

/// What the OS says about Tailscale's service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Running,
    Stopped,
    /// Stopped and not set to start by itself.
    Disabled,
    Missing,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawStatus {
    backend_state: String,
    #[serde(default)]
    have_node_key: bool,
    #[serde(rename = "Self")]
    this: Option<RawPeer>,
    #[serde(default)]
    health: Option<Vec<String>>,
    #[serde(default)]
    peer: Option<std::collections::HashMap<String, RawPeer>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawPeer {
    online: Option<bool>,
    #[serde(default)]
    active: bool,
    key_expiry: Option<String>,
}

fn parse(json: &str) -> Option<Status> {
    let raw: RawStatus = serde_json::from_str(json).ok()?;
    let online = raw.this.as_ref().and_then(|s| s.online);
    let state = match raw.backend_state.as_str() {
        // Very old clients don't report `Online`.
        "Running" if online != Some(false) => State::Connected,
        "Stopped" => State::TurnedOff,
        "NeedsLogin" if raw.have_node_key => State::LoginExpired,
        "NeedsLogin" => State::SignedOut,
        "NeedsMachineAuth" => State::NeedsApproval,
        "InUseOtherUser" => State::OtherUser,
        _ => State::Offline, // Running without its servers, Starting, NoState
    };
    let key_expiry = raw
        .this
        .and_then(|s| s.key_expiry)
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
        .map(|t| t.timestamp_millis());
    Some(Status { state, health: raw.health.unwrap_or_default(), key_expiry })
}

/// Puts the client's answer and the OS's view of the service together.
/// `app_running` is None where Tailscale doesn't depend on an app.
fn classify(cli: Cli, service: impl FnOnce() -> Service, app_running: impl FnOnce() -> Option<bool>) -> Status {
    if let Cli::Answered(json) = &cli {
        if let Some(mut st) = parse(json) {
            if st.state == State::Offline && app_running() == Some(false) {
                st.state = State::AppClosed;
            }
            return st;
        }
    }
    if let Cli::Failed(e) = &cli {
        if e.contains("already in use") || e.contains("running in server mode") {
            return State::OtherUser.into();
        }
    }
    match service() {
        Service::Stopped => State::ServiceStopped,
        Service::Disabled => State::ServiceDisabled,
        _ if cli == Cli::Missing => State::NotInstalled,
        Service::Running => State::NotResponding,
        // The client is there but the OS knows no service for it: leftovers
        // of an uninstall on Windows, or a hand-started daemon on Linux.
        Service::Missing if cfg!(windows) => State::NotInstalled,
        Service::Missing => State::ServiceStopped,
    }
    .into()
}

/// When the client was last found idle because its app isn't running.
static FOUND_IDLE: Mutex<Option<Instant>> = Mutex::new(None);

/// Asks the client on this machine how it's doing. Read-only.
pub fn check() -> Status {
    // Asking an idle client wakes it for a moment, and its adapter coming up
    // counts as a network change that would trigger the next check. So don't
    // ask again right away unless the app is back.
    let mut idle = FOUND_IDLE.lock().unwrap_or_else(|e| e.into_inner());
    if idle.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) && plat::app_running() == Some(false) {
        return State::AppClosed.into();
    }
    let st = ask();
    *idle = (st.state == State::AppClosed).then(Instant::now);
    st
}

fn ask() -> Status {
    #[cfg(windows)]
    {
        // Cheap here, and saves waiting for a client that can't answer.
        let s = plat::service();
        if s != Service::Running {
            return classify(Cli::Failed(String::new()), || s, plat::app_running);
        }
    }
    classify(cli(&["status", "--json", "--peers=false"]), plat::service, plat::app_running)
}

/// Whether another device exchanged traffic with this one in the last couple
/// of minutes. Tailscale connections outlive the link to its servers, and a
/// restart would cut them (and any Tailscale SSH session).
pub fn in_use() -> bool {
    match cli(&["status", "--json"]) {
        Cli::Answered(json) => any_active_peer(&json),
        _ => false,
    }
}

fn any_active_peer(json: &str) -> bool {
    serde_json::from_str::<RawStatus>(json).ok().and_then(|r| r.peer).is_some_and(|p| p.values().any(|p| p.active))
}

/// Whether Tailscale's control server really answers, not just accepts a
/// connection. During an outage of theirs, restarting the client would make
/// things worse: a running client keeps its connections, a fresh one can't
/// get any.
pub fn servers_answer(timeout: Duration) -> bool {
    let ask = || -> Option<bool> {
        let addr = "controlplane.tailscale.com:80".to_socket_addrs().ok()?.find(|a| a.is_ipv4())?;
        let mut s = TcpStream::connect_timeout(&addr, timeout).ok()?;
        s.set_read_timeout(Some(timeout)).ok()?;
        s.set_write_timeout(Some(timeout)).ok()?;
        s.write_all(b"GET /generate_204 HTTP/1.1\r\nHost: controlplane.tailscale.com\r\nUser-Agent: Lifeline\r\nConnection: close\r\n\r\n")
            .ok()?;
        let mut head = [0u8; 12];
        s.read_exact(&mut head).ok()?;
        Some(&head[9..] == b"204")
    };
    ask().unwrap_or(false)
}

/// Starts or restarts Tailscale's service and waits until it runs.
pub fn apply(fix: Fix) -> Result<(), String> {
    match fix {
        Fix::Start => plat::start(),
        Fix::Restart => plat::restart(),
    }
}

/// Whether this process is allowed to do that.
pub fn can_apply(fix: Fix, admin: bool) -> bool {
    // Tailscale's installer lets every Windows user start its service, but
    // only administrators may stop it.
    admin || (cfg!(windows) && fix == Fix::Start)
}

/// How long to wait after the nth fix that didn't help.
pub fn backoff(n: u32) -> Duration {
    Duration::from_secs(60 * (5u64 << n.saturating_sub(1).min(4)).min(60))
}

fn cli(args: &[&str]) -> Cli {
    match plat::command() {
        Some(mut c) => run(c.args(args), CLI_TIMEOUT),
        None => Cli::Missing,
    }
}

/// Runs a command, but never longer than `timeout`.
pub fn run(cmd: &mut Command, timeout: Duration) -> Cli {
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Cli::Missing,
        Err(e) => return Cli::Failed(e.to_string()),
    };
    // Read on threads, so a full pipe can't block the child.
    fn drain(r: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    }
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Cli::TimedOut;
            }
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        Cli::Answered(out)
    } else {
        Cli::Failed(err.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(backend: &str, key: bool, online: bool) -> String {
        format!(
            r#"{{"Version":"1.106.6","BackendState":"{backend}","HaveNodeKey":{key},"TailscaleIPs":null,
                "Self":{{"HostName":"pc","Online":{online},"Active":false,"KeyExpiry":"2027-04-12T03:09:42Z"}},
                "Health":["Tailscale is stopped."],"Peer":null,"User":null}}"#
        )
    }
    fn state_of(json: String) -> State {
        classify(Cli::Answered(json), || unreachable!("the client answered"), || Some(true)).state
    }

    #[test]
    fn reads_the_clients_answer() {
        assert_eq!(state_of(status("Running", true, true)), State::Connected);
        // The case a server probe can't see: running, but shown as offline.
        assert_eq!(state_of(status("Running", true, false)), State::Offline);
        assert_eq!(state_of(status("Starting", true, false)), State::Offline);
        assert_eq!(state_of(status("NoState", true, false)), State::Offline);
        assert_eq!(state_of(status("Stopped", true, false)), State::TurnedOff);
        assert_eq!(state_of(status("NeedsLogin", true, false)), State::LoginExpired);
        assert_eq!(state_of(status("NeedsLogin", false, false)), State::SignedOut);
        assert_eq!(state_of(status("NeedsMachineAuth", true, false)), State::NeedsApproval);
        assert_eq!(parse(&status("Running", true, true)).unwrap().key_expiry, Some(1_807_499_382_000));
    }

    #[test]
    fn tolerates_missing_and_null_fields() {
        // What a fresh, signed-out client sends.
        let fresh = r#"{"BackendState":"NeedsLogin","Self":{"Online":false},"Health":null,"Peer":null}"#;
        assert_eq!(parse(fresh).unwrap(), State::SignedOut.into());
        // Old clients without `Online`.
        assert_eq!(parse(r#"{"BackendState":"Running","Self":{}}"#).unwrap().state, State::Connected);
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn closed_app_explains_offline_only() {
        let app = |json: String| classify(Cli::Answered(json), || Service::Running, || Some(false)).state;
        assert_eq!(app(status("NoState", true, false)), State::AppClosed);
        assert_eq!(app(status("Running", true, true)), State::Connected); // "Run unattended"
        assert_eq!(app(status("Stopped", true, false)), State::TurnedOff);
    }

    #[test]
    fn asks_the_service_when_the_client_is_silent() {
        let with = |cli: Cli, s: Service| classify(cli, || s, || None).state;
        let dead = || Cli::Failed("failed to connect to local tailscaled; it doesn't appear to be running".into());
        assert_eq!(with(dead(), Service::Stopped), State::ServiceStopped);
        assert_eq!(with(dead(), Service::Disabled), State::ServiceDisabled);
        assert_eq!(with(dead(), Service::Running), State::NotResponding);
        assert_eq!(with(Cli::TimedOut, Service::Running), State::NotResponding);
        assert_eq!(with(Cli::TimedOut, Service::Stopped), State::ServiceStopped);
        assert_eq!(with(Cli::Missing, Service::Missing), State::NotInstalled);
        assert_eq!(with(Cli::Answered("garbage".into()), Service::Running), State::NotResponding);
        let busy = r#"Tailscale already in use ("PC\\ana"); connection from "PC\\ben" not allowed"#;
        assert_eq!(with(Cli::Failed(busy.into()), Service::Running), State::OtherUser);
    }

    #[test]
    fn finds_active_peers() {
        let with = |a: bool| format!(r#"{{"BackendState":"Running","Peer":{{"k1":{{"Active":false}},"k2":{{"Active":{a}}}}}}}"#);
        assert!(any_active_peer(&with(true)));
        assert!(!any_active_peer(&with(false)));
        assert!(!any_active_peer(&status("Running", true, true)));
    }

    #[test]
    fn choices_are_never_overridden() {
        for s in [State::TurnedOff, State::SignedOut, State::OtherUser, State::ServiceDisabled, State::NotInstalled] {
            assert!(s.is_choice() && s.fix().is_none(), "{s:?}");
        }
        let mins: Vec<u64> = (1..8).map(|n| backoff(n).as_secs() / 60).collect();
        assert_eq!(mins, [5, 10, 20, 40, 60, 60, 60]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_frozen_command_is_cut_off() {
        let t = Instant::now();
        assert_eq!(run(Command::new("sleep").arg("30"), Duration::from_millis(200)), Cli::TimedOut);
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_eq!(run(&mut Command::new("/no/such/program"), Duration::from_secs(1)), Cli::Missing);
        assert_eq!(run(Command::new("echo").arg("hi"), Duration::from_secs(5)), Cli::Answered("hi\n".into()));
    }
}
