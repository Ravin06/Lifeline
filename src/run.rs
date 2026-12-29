//! Runs other programs without ever getting stuck on them.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How it went.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// There is no such program.
    Missing,
    TimedOut,
    /// It reported failure; this is what it wrote to stderr.
    Failed(String),
    /// It succeeded; this is what it wrote to stdout.
    Answered(String),
}

impl Outcome {
    /// Why it didn't work, in a few words.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn problem(&self) -> String {
        match self {
            Outcome::Missing => "program not found".into(),
            Outcome::TimedOut => "it took too long".into(),
            Outcome::Failed(e) if !e.is_empty() => e.clone(),
            _ => "unknown error".into(),
        }
    }
}

/// Runs a command, but never longer than `timeout`.
pub fn run(cmd: &mut Command, timeout: Duration) -> Outcome {
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Outcome::Missing,
        Err(e) => return Outcome::Failed(e.to_string()),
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
                return Outcome::TimedOut;
            }
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        Outcome::Answered(out)
    } else {
        Outcome::Failed(err.trim().to_string())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_frozen_command_is_cut_off() {
        let t = Instant::now();
        assert_eq!(run(Command::new("sleep").arg("30"), Duration::from_millis(200)), Outcome::TimedOut);
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_eq!(run(&mut Command::new("/no/such/program"), Duration::from_secs(1)), Outcome::Missing);
        assert_eq!(run(Command::new("echo").arg("hi"), Duration::from_secs(5)), Outcome::Answered("hi\n".into()));
    }
}
