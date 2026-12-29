//! Installing a new version on Linux: unpack the release and let its own
//! install.sh do the rest, the same as updating by hand.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::run::{run, Outcome};
use crate::{config, sys};

#[cfg(target_arch = "aarch64")]
const FOLDER: &str = "lifeline-linux-arm64";
#[cfg(target_arch = "aarch64")]
pub const ASSET: &str = "lifeline-linux-arm64.tar.gz";
#[cfg(not(target_arch = "aarch64"))]
const FOLDER: &str = "lifeline-linux-x86_64";
#[cfg(not(target_arch = "aarch64"))]
pub const ASSET: &str = "lifeline-linux-x86_64.tar.gz";

/// Where install.sh puts the program.
const INSTALLED: &str = "/usr/local/bin/lifeline";

pub fn curl() -> Command {
    let mut c = Command::new("curl");
    c.env("LC_ALL", "C");
    c
}

/// Only the service that install.sh sets up can update itself. A copy that was
/// started by hand, built from source or packaged by a distro is left alone.
pub fn can_install() -> Result<(), String> {
    let service = std::env::var_os("INVOCATION_ID").is_some(); // set by systemd
    if service && sys::is_admin() && std::env::current_exe().is_ok_and(|p| p == Path::new(INSTALLED)) {
        Ok(())
    } else {
        Err("only the service that install.sh sets up can update itself".into())
    }
}

fn folder() -> PathBuf {
    config::data_dir().join("update")
}

pub fn download_path() -> Result<PathBuf, String> {
    let dir = folder();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't write to {}: {e}", dir.display()))?;
    Ok(dir.join(ASSET))
}

pub fn unpack(archive: &Path) -> Result<PathBuf, String> {
    let dir = folder();
    let mut tar = Command::new("tar");
    tar.arg("--no-same-owner").arg("-xzf").arg(archive).arg("-C").arg(&dir);
    match run(&mut tar, Duration::from_secs(60)) {
        Outcome::Answered(_) => Ok(dir.join(FOLDER).join("lifeline")),
        other => Err(format!("couldn't unpack the download: {}", other.problem())),
    }
}

/// The service itself can't write to /usr, and restarting it would kill
/// anything it started. So systemd runs the installer separately, and that
/// replaces and restarts this service. When it works, this never returns.
pub fn install(program: &Path) -> Result<(), String> {
    let script = program.with_file_name("install.sh");
    let mut c = Command::new("systemd-run");
    c.args(["--quiet", "--collect", "--wait", "--unit=lifeline-update", "/bin/bash"]).arg(&script);
    match run(&mut c, Duration::from_secs(180)) {
        Outcome::Answered(_) => Err("the installer finished, but didn't restart Lifeline".into()),
        // What it printed is in the journal, not in systemd-run's output.
        _ => Err("the installer failed, see `journalctl -u lifeline-update`".into()),
    }
}

pub fn clean_up() {
    let _ = std::fs::remove_dir_all(folder());
}
