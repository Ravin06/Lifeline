//! The Linux dashboard: a tiny HTTP server (std only) that serves the same
//! React + Bklit UI as the Windows app window.
//!
//!   GET  /           the UI, with the current state inlined
//!   GET  /api/state  current state as JSON (the UI polls this)
//!   POST /api/cmd    a command from the UI, e.g. {"cmd":"revive"}
//!
//! Safety: it listens on 127.0.0.1 by default. When bound to loopback it only
//! answers requests whose Host is loopback (blocks DNS-rebinding attacks), and
//! commands need an `X-Lifeline: 1` header, which a web page on another
//! origin can't send without a CORS preflight that this server never approves.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::watchdog::Cmd;

const UI_HTML: &str = include_str!("../../ui/dist/index.html");

pub type SharedState = Arc<Mutex<String>>;

pub fn serve(addr: &str, state: SharedState, tx: Sender<Cmd>) -> std::io::Result<()> {
    let bind: SocketAddr = addr
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| std::io::Error::other("no address"))?;
    let listener = TcpListener::bind(bind)?;
    let loopback = bind.ip().is_loopback();
    for stream in listener.incoming().flatten() {
        let (state, tx) = (state.clone(), tx.clone());
        std::thread::spawn(move || {
            let _ = handle(stream, &state, &tx, loopback);
        });
    }
    Ok(())
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let mut reader = BufReader::new(stream.take(128 * 1024));
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.split('?').next()?.to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).ok()? == 0 {
            return None;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
        if headers.len() > 100 {
            return None;
        }
    }
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    if len > 64 * 1024 {
        return None;
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body).ok()?;
    Some(Request { method, path, headers, body })
}

fn respond(mut stream: &TcpStream, status: &str, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}

fn host_is_loopback(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    name == "localhost" || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// State JSON made safe to inline in a <script> tag.
fn script_safe(json: &str) -> String {
    json.replace("</", "<\\/").replace("<!--", "<\\!--")
}

fn page(state: &str) -> String {
    let inject = format!(
        "<head><script>window.__LIFELINE_HTTP__=true;window.__LIFELINE_STATE__={};</script>",
        script_safe(state)
    );
    UI_HTML.replacen("<head>", &inject, 1)
}

fn handle(stream: TcpStream, state: &SharedState, tx: &Sender<Cmd>, loopback: bool) -> std::io::Result<()> {
    let Some(req) = read_request(&stream) else {
        return respond(&stream, "400 Bad Request", "text/plain", b"bad request");
    };
    if loopback && !req.header("host").is_some_and(host_is_loopback) {
        return respond(&stream, "403 Forbidden", "text/plain", b"forbidden host");
    }
    let current = state.lock().map(|s| s.clone()).unwrap_or_else(|_| "null".into());
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            respond(&stream, "200 OK", "text/html; charset=utf-8", page(&current).as_bytes())
        }
        ("GET", "/api/state") => respond(&stream, "200 OK", "application/json", current.as_bytes()),
        ("POST", "/api/cmd") => {
            if req.header("x-lifeline") != Some("1") {
                return respond(&stream, "403 Forbidden", "text/plain", b"missing X-Lifeline header");
            }
            let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
            let cmd = match v["cmd"].as_str() {
                Some("check") => Some(Cmd::CheckNow),
                Some("revive") => Some(Cmd::ReviveNow),
                Some("pause") => Some(Cmd::SetPaused(v["value"].as_bool().unwrap_or(false))),
                Some("saveSettings") => Some(Cmd::SaveSettings(v["value"].clone())),
                _ => None,
            };
            if let Some(c) = cmd {
                let _ = tx.send(c);
            }
            respond(&stream, "204 No Content", "text/plain", b"")
        }
        ("GET", "/favicon.ico") => respond(&stream, "404 Not Found", "text/plain", b""),
        _ => respond(&stream, "404 Not Found", "text/plain", b"not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_hosts() {
        assert!(host_is_loopback("localhost:7878"));
        assert!(host_is_loopback("127.0.0.1:7878"));
        assert!(host_is_loopback("[::1]:7878"));
        assert!(host_is_loopback("localhost"));
        assert!(!host_is_loopback("evil.example:7878"));
        assert!(!host_is_loopback("127.0.0.1.evil.example"));
    }

    #[test]
    fn script_escaping() {
        assert_eq!(script_safe(r#"{"ssid":"</script><x>"}"#), r#"{"ssid":"<\/script><x>"}"#);
    }
}
