//! Tailscale on Linux: the `tailscale` command and the `tailscaled` systemd
//! service.

use std::process::Command;
use std::time::Duration;

use crate::run::{run, Outcome};
use crate::tailscale::Service;

/// The packages from tailscale.com and most distros, then the snap.
const UNITS: [&str; 2] = ["tailscaled.service", "snap.tailscale.tailscaled.service"];

pub fn command() -> Option<Command> {
    // The snap's folder isn't in the PATH systemd gives to services.
    let snap = "/snap/bin/tailscale";
    let in_path = std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("tailscale").is_file()));
    let mut c = match in_path {
        true => Command::new("tailscale"),
        false if std::path::Path::new(snap).exists() => Command::new(snap),
        false => return None,
    };
    c.env("LC_ALL", "C");
    Some(c)
}

fn systemctl(args: &[&str], timeout: Duration) -> Outcome {
    run(Command::new("systemctl").arg("--no-ask-password").args(args).env("LC_ALL", "C"), timeout)
}

/// The installed unit and its state.
fn unit() -> Option<(&'static str, Service)> {
    UNITS.into_iter().find_map(|u| {
        match systemctl(&["show", "-p", "LoadState,ActiveState,UnitFileState", u], Duration::from_secs(5)) {
            Outcome::Answered(out) => parse_unit(&out).map(|s| (u, s)),
            _ => None,
        }
    })
}

fn parse_unit(show: &str) -> Option<Service> {
    let get = |k: &str| show.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("");
    match (get("LoadState"), get("ActiveState"), get("UnitFileState")) {
        ("masked", ..) => Some(Service::Disabled),
        ("loaded", "inactive" | "failed", "disabled" | "masked") => Some(Service::Disabled),
        ("loaded", "inactive" | "failed", _) => Some(Service::Stopped),
        ("loaded", ..) => Some(Service::Running),
        _ => None,
    }
}

pub fn service() -> Service {
    unit().map_or(Service::Missing, |(_, s)| s)
}

/// On Linux, Tailscale doesn't depend on an app.
pub fn app_running() -> Option<bool> {
    None
}

fn control(verb: &str) -> Result<(), String> {
    let (unit, _) = unit().ok_or("no tailscaled service found in systemd")?;
    match systemctl(&[verb, unit], Duration::from_secs(60)) {
        Outcome::Answered(_) => Ok(()),
        Outcome::Failed(e) => Err(e),
        Outcome::TimedOut => Err(format!("`systemctl {verb} {unit}` didn't finish within a minute")),
        Outcome::Missing => Err("systemctl not found".into()),
    }
}

pub fn start() -> Result<(), String> {
    control("start")
}

pub fn restart() -> Result<(), String> {
    control("restart")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_systemd_units() {
        let u = |l: &str, a: &str, f: &str| parse_unit(&format!("LoadState={l}\nActiveState={a}\nUnitFileState={f}\n"));
        assert_eq!(u("loaded", "active", "enabled"), Some(Service::Running));
        assert_eq!(u("loaded", "activating", "enabled"), Some(Service::Running));
        assert_eq!(u("loaded", "inactive", "enabled"), Some(Service::Stopped));
        assert_eq!(u("loaded", "failed", "enabled"), Some(Service::Stopped));
        assert_eq!(u("loaded", "inactive", "disabled"), Some(Service::Disabled));
        assert_eq!(u("masked", "inactive", "masked"), Some(Service::Disabled));
        assert_eq!(u("not-found", "inactive", ""), None);
    }
}
