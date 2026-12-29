//! Connectivity probes.
//!
//! These are better than a plain ping:
//!  * TCP connects to well-known anycast IPs on port 443: no DNS needed, and
//!    unlike ICMP ping they are almost never blocked by networks or firewalls.
//!  * A DNS lookup, because Tailscale is useless if names don't resolve.
//!  * Microsoft's own connectivity test URL (what Windows uses to decide
//!    "No internet"), which also catches captive portals / sign-in pages.
//!  * Optionally, Tailscale's coordination server, the thing that decides
//!    whether your machine shows as online.
//! All probes run in parallel, so a check takes at most `probe_timeout_ms`.
//! When the internet works, the Tailscale client on this machine is asked too
//! (see `crate::tailscale`).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::tailscale;

#[derive(Clone, Debug, PartialEq)]
pub enum Health {
    Online,
    /// Connected, but something important is broken (DNS, or a sign-in page).
    Limited(String),
    Offline,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub health: Health,
    pub latency_ms: Option<u32>,
    /// Whether Tailscale's servers can be reached from this network.
    pub tailscale_servers: Option<bool>,
    /// How the Tailscale client on this machine is doing. None when it wasn't
    /// asked: the internet is down, or the check is switched off.
    pub tailscale: Option<tailscale::Status>,
    pub captive_portal: bool,
}

impl Report {
    /// Whether Lifeline should treat this as "down" and start reviving Wi-Fi.
    /// A captive portal isn't: toggling Wi-Fi won't sign you in.
    pub fn needs_recovery(&self) -> bool {
        match &self.health {
            Health::Online => false,
            Health::Offline => true,
            Health::Limited(_) => !self.captive_portal,
        }
    }
}

enum Msg {
    Tcp(Option<u32>),
    Dns(bool),
    Http(Option<bool>), // Some(true)=genuine, Some(false)=intercepted, None=failed
    TailscaleServers(bool),
}

fn tcp_latency(addr: &SocketAddr, timeout: Duration) -> Option<u32> {
    let start = Instant::now();
    TcpStream::connect_timeout(addr, timeout).ok().map(|_| start.elapsed().as_millis() as u32)
}

fn resolve(host: &str) -> Option<SocketAddr> {
    host.to_socket_addrs().ok()?.find(|a| a.is_ipv4()).or_else(|| host.to_socket_addrs().ok()?.next())
}

fn http_connect_test(timeout: Duration) -> Option<bool> {
    let addr = resolve("www.msftconnecttest.com:80")?;
    let mut s = TcpStream::connect_timeout(&addr, timeout).ok()?;
    s.set_read_timeout(Some(timeout)).ok()?;
    s.set_write_timeout(Some(timeout)).ok()?;
    s.write_all(b"GET /connecttest.txt HTTP/1.1\r\nHost: www.msftconnecttest.com\r\nUser-Agent: Lifeline\r\nConnection: close\r\n\r\n")
        .ok()?;
    let mut buf = Vec::new();
    let _ = s.take(16 * 1024).read_to_end(&mut buf);
    if buf.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(&buf);
    Some(text.contains("Microsoft Connect Test"))
}

pub fn check(cfg: &Config) -> Report {
    let timeout = Duration::from_millis(cfg.probe_timeout_ms);
    let (tx, rx) = mpsc::channel::<Msg>();
    let mut expected = 0;

    for target in &cfg.tcp_targets {
        if let Ok(addr) = target.parse::<SocketAddr>() {
            let tx = tx.clone();
            expected += 1;
            thread::spawn(move || {
                let _ = tx.send(Msg::Tcp(tcp_latency(&addr, timeout)));
            });
        }
    }
    {
        let tx = tx.clone();
        expected += 1;
        thread::spawn(move || {
            let ok = resolve("www.msftconnecttest.com:80").is_some() || resolve("one.one.one.one:443").is_some();
            let _ = tx.send(Msg::Dns(ok));
        });
    }
    {
        let tx = tx.clone();
        expected += 1;
        thread::spawn(move || {
            let _ = tx.send(Msg::Http(http_connect_test(timeout)));
        });
    }
    if cfg.check_tailscale {
        let tx = tx.clone();
        expected += 1;
        thread::spawn(move || {
            let ok = resolve("controlplane.tailscale.com:443").is_some_and(|a| tcp_latency(&a, timeout).is_some());
            let _ = tx.send(Msg::TailscaleServers(ok));
        });
    }
    drop(tx);

    // Collect until everything answered or the deadline passes. Threads that
    // are still stuck (e.g. a hung DNS lookup) finish on their own later.
    let deadline = Instant::now() + timeout + Duration::from_millis(1500);
    let (mut best_ms, mut dns_ok, mut http, mut servers) = (None::<u32>, false, None, None);
    for _ in 0..expected {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(Msg::Tcp(ms)) => {
                if let Some(ms) = ms {
                    best_ms = Some(best_ms.map_or(ms, |b: u32| b.min(ms)));
                }
            }
            Ok(Msg::Dns(ok)) => dns_ok = ok,
            Ok(Msg::Http(h)) => http = h,
            Ok(Msg::TailscaleServers(ok)) => servers = Some(ok),
            Err(_) => break,
        }
    }
    if cfg.check_tailscale && servers.is_none() {
        servers = Some(false);
    }

    let captive = http == Some(false);
    let health = if best_ms.is_none() && http != Some(true) {
        Health::Offline
    } else if !dns_ok && http != Some(true) {
        Health::Limited("DNS isn't resolving".into())
    } else if captive {
        Health::Limited("Network wants a sign-in (captive portal)".into())
    } else {
        Health::Online
    };

    let client = (cfg.check_tailscale && health == Health::Online).then(tailscale::check);

    Report { health, latency_ms: best_ms, tailscale_servers: servers, tailscale: client, captive_portal: captive }
}
