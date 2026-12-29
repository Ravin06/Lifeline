// Lifeline: keeps your machine's connection alive so Tailscale stays up.
// When the internet drops, it switches Wi-Fi off and on again, retrying until
// the network lets you back in.
//
//   Windows: a tray app with a native dashboard window   (src/win)
//   Linux:   a systemd service with a web dashboard       (src/linux)

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod art;
mod config;
mod forensics;
mod probe;
mod run;
mod tailscale;
mod update;
mod vpn;
mod watchdog;

#[cfg(windows)]
mod win;
#[cfg(windows)]
use win::{sys, wifi};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::{sys, wifi};

fn main() {
    #[cfg(windows)]
    win::app::main();
    #[cfg(target_os = "linux")]
    linux::daemon::main();
}
