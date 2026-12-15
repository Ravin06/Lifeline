//! Lifeline for Linux: a daemon (normally a systemd service) plus a web
//! dashboard. Built for headless boxes like the NVIDIA DGX Spark.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use super::server;
use crate::watchdog::{self, Cmd, Snapshot};
use crate::{config, probe, sys, wifi};

const HELP: &str = "\
Lifeline: keeps this machine online so Tailscale never loses it.

USAGE:
    lifeline [run]       run the watchdog and dashboard (what the systemd service does)
    lifeline status      show the running watchdog's status
    lifeline diagnose    read-only self-test (never touches Wi-Fi)
    lifeline --version

Dashboard: http://127.0.0.1:7878 (set dashboard_addr in config.toml).
From another machine:  ssh -L 7878:127.0.0.1:7878 <this-host>
                  or:  sudo tailscale serve --bg 7878
";

pub fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        None | Some("run") | Some("--daemon") => run(),
        Some("status") => status(),
        Some("diagnose") | Some("--diagnose") => diagnose(),
        Some("--version") | Some("-V") => println!("lifeline {}", env!("CARGO_PKG_VERSION")),
        Some("--help") | Some("-h") | Some("help") => print!("{HELP}"),
        Some(other) => {
            eprintln!("Unknown command: {other}\n\n{HELP}");
            std::process::exit(2);
        }
    }
}

fn run() {
    if !sys::claim_single_instance() {
        eprintln!("Lifeline is already running. Try `lifeline status`.");
        std::process::exit(1);
    }
    let (cfg, _, _) = config::load();
    let state: server::SharedState = Arc::new(Mutex::new("null".into()));

    let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
    {
        let state = state.clone();
        std::thread::spawn(move || {
            let publish = Box::new(move |s: Snapshot| {
                if let Ok(mut st) = state.lock() {
                    *st = s.json;
                }
            });
            watchdog::Watchdog::new(cmd_rx, publish).run();
        });
    }
    {
        let (net_tx, net_rx) = mpsc::channel::<()>();
        sys::watch_network_changes(net_tx);
        let cmd_tx = cmd_tx.clone();
        std::thread::spawn(move || {
            while net_rx.recv().is_ok() {
                if cmd_tx.send(Cmd::NetChanged).is_err() {
                    break;
                }
            }
        });
    }

    println!("Data folder: {}", config::data_dir().display());
    println!("Dashboard:   http://{}", cfg.dashboard_addr);
    if let Err(e) = server::serve(&cfg.dashboard_addr, state, cmd_tx.clone()) {
        eprintln!("Dashboard disabled: could not listen on {}: {e}", cfg.dashboard_addr);
        // Keep watching the network without the dashboard. `cmd_tx` stays
        // alive here, so the watchdog keeps running.
        loop {
            std::thread::park();
        }
    }
}

/// Fetches /api/state from the running daemon.
fn fetch_state(addr: &str) -> Result<serde_json::Value, String> {
    let mut target: SocketAddr = addr
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("bad dashboard_addr")?;
    if target.ip().is_unspecified() {
        target.set_ip([127, 0, 0, 1].into());
    }
    let mut s = TcpStream::connect_timeout(&target, Duration::from_secs(3))
        .map_err(|e| format!("can't reach Lifeline at {target} ({e}). Is it running? Try `systemctl status lifeline`."))?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    write!(s, "GET /api/state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").map_err(|e| e.to_string())?;
    let mut resp = String::new();
    s.read_to_string(&mut resp).map_err(|e| e.to_string())?;
    let body = resp.split_once("\r\n\r\n").map(|(_, b)| b).ok_or("bad response")?;
    serde_json::from_str(body).map_err(|e| e.to_string())
}

/// The dashboard address of the running service. A normal user's own config
/// folder isn't the service's, so prefer the service's config when readable.
fn service_addr() -> String {
    if std::env::var_os("LIFELINE_DIR").is_none() && !sys::is_admin() {
        if let Ok(text) = std::fs::read_to_string("/var/lib/lifeline/config.toml") {
            if let Ok(c) = toml::from_str::<config::Config>(&text) {
                return c.dashboard_addr;
            }
        }
    }
    config::load().0.dashboard_addr
}

fn status() {
    let addr = service_addr();
    let v = match fetch_state(&addr) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let color = match v["mood"].as_str().unwrap_or("") {
        "online" => "\x1b[32m",
        "limited" => "\x1b[33m",
        "offline" => "\x1b[31m",
        "reviving" => "\x1b[35m",
        _ => "\x1b[90m",
    };
    let s = |k: &str| v[k].as_str().unwrap_or("—").to_string();
    println!("{color}●\x1b[0m \x1b[1mLifeline\x1b[0m · {}", s("headline"));
    println!("  {}", s("detail"));
    let wifi = &v["wifi"];
    if wifi.is_null() {
        println!("  Wi-Fi       no adapter");
    } else {
        println!(
            "  Wi-Fi       {} ({})",
            wifi["ssid"].as_str().unwrap_or(if wifi["connected"].as_bool() == Some(true) { "connected" } else { "not connected" }),
            wifi["alias"].as_str().unwrap_or("?")
        );
    }
    println!(
        "  Tailscale   {}",
        match v["tailscaleOk"].as_bool() {
            Some(true) => "reachable",
            Some(false) => "unreachable",
            None => "not checked",
        }
    );
    if let Some(vpn) = v["vpn"].as_str() {
        println!("  VPN         {vpn}");
    }
    println!(
        "  Uptime      {:.2}% · {} recoveries",
        v["uptimePct"].as_f64().unwrap_or(0.0),
        v["recoveries"].as_u64().unwrap_or(0)
    );
    println!("  Dashboard   http://{addr}");
    if let Some(events) = v["events"].as_array() {
        println!("\n  Recent activity:");
        for e in events.iter().take(6) {
            let t = e["t"].as_i64().unwrap_or(0);
            let when = chrono::DateTime::from_timestamp_millis(t)
                .map(|d| d.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
                .unwrap_or_default();
            println!("  {when}  {}", e["text"].as_str().unwrap_or(""));
        }
    }
}

fn diagnose() {
    let (cfg, _, err) = config::load();
    println!("Lifeline {} diagnose (read-only)\n", env!("CARGO_PKG_VERSION"));
    println!("data folder:   {}", config::data_dir().display());
    println!("config error:  {err:?}");
    println!("root:          {}", sys::is_admin());
    let t = Instant::now();
    let r = probe::check(&cfg);
    println!("probe:         {:?} in {} ms", r.health, t.elapsed().as_millis());
    println!("latency:       {:?} ms", r.latency_ms);
    println!("tailscale:     {:?}", r.tailscale_ok);
    println!("vpn:           {}", crate::vpn::active().unwrap_or_else(|| "none".into()));
    println!("needs revive:  {}", r.needs_recovery());
    println!("wifi:          {:#?}", wifi::primary());
    println!("nm permissions:{:?}", wifi::radio_access());
    println!("radio off:     {}", wifi::radio_is_off());
    use crate::forensics::plat;
    let dev = wifi::primary().map(|w| w.id).unwrap_or_default();
    let link = plat::link(&dev);
    println!("power:         {:?}", plat::power());
    println!("radios:        {:?}", plat::radio());
    println!("link:          {link:?}");
    if let Some(g) = &link.gateway {
        println!("router answers:{}", plat::gateway_alive(g));
    }
    println!("last drop:     {:?}", plat::last_disconnect(&dev, Duration::from_secs(86_400)));
    println!("heartbeat:     {:?}", crate::forensics::read_heartbeat());
}
