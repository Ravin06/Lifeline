//! Small Linux integrations: single instance, root check, notifications and
//! instant network-change events.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::OnceLock;
use std::time::Duration;

static LOCK: OnceLock<File> = OnceLock::new();

/// Returns false if another copy of Lifeline is already running.
pub fn claim_single_instance() -> bool {
    let path = std::env::temp_dir().join("lifeline.lock");
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .or_else(|_| File::open(&path)); // a lock made by root is still lockable read-only
    match file {
        Ok(f) => match f.try_lock() {
            Ok(()) => {
                let _ = LOCK.set(f); // held for the life of the process
                true
            }
            Err(_) => false,
        },
        Err(_) => true, // can't tell: don't block startup
    }
}

/// Whether Lifeline runs as root (effective uid 0).
pub fn is_admin() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(2).map(|euid| euid == "0"))
        })
        .unwrap_or(false)
}

/// On Linux, systemd decides whether Lifeline starts at boot.
pub fn autostart_enabled() -> bool {
    false
}

/// Logs the message to the journal, and shows a desktop notification when
/// Lifeline runs inside a desktop session.
pub fn notify(title: &str, body: &str) {
    println!("[NOTICE] {title}: {body}");
    if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let _ = Command::new("notify-send")
            .args(["--app-name=Lifeline", title, body])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// Calls `tx` whenever the kernel reports a link or address change, so
/// Lifeline can check right away instead of waiting for the next scheduled
/// check. Uses `ip monitor` from iproute2.
pub fn watch_network_changes(tx: Sender<()>) {
    std::thread::spawn(move || loop {
        let child = Command::new("ip")
            .args(["-o", "monitor", "link", "address"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return };
        if let Some(out) = child.stdout.take() {
            for _line in BufReader::new(out).lines() {
                if tx.send(()).is_err() {
                    let _ = child.kill();
                    return;
                }
            }
        }
        let _ = child.wait();
        std::thread::sleep(Duration::from_secs(5));
    });
}
