//! Keeps Lifeline itself up to date, when `auto_update` is on.
//!
//! Every few hours it asks GitHub for the latest release. If that is newer, it
//! downloads this platform's file from it, checks it against the release's
//! SHA256SUMS.txt, and runs it once to see that it starts here and really is
//! that version. Only then does `plat::install` put it in place.
//!
//! Downloads go through `curl`, which Windows 10+ and Linux both come with, so
//! Lifeline needs no TLS library of its own.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config;
#[cfg(target_os = "linux")]
use crate::linux::update as plat;
use crate::run::{run, Outcome};
#[cfg(windows)]
use crate::win::update as plat;

const REPO: &str = "https://github.com/Ravin06/Lifeline";

/// How long after starting to look for the first time, how often after that,
/// and how soon to try again when something went wrong.
pub const FIRST: Duration = Duration::from_secs(60);
pub const EVERY: Duration = Duration::from_secs(6 * 3600);
pub const RETRY: Duration = Duration::from_secs(3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version(u32, u32, u32);

impl Version {
    /// Exactly "1.2.3". Anything else (such as a pre-release) isn't for us.
    fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten());
        let v = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(v)
    }

    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("x.y.z in Cargo.toml")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// A new version, downloaded and checked, waiting to be installed.
#[derive(Debug)]
pub struct Ready {
    pub version: Version,
    pub program: PathBuf,
}

/// Where releases come from. Debug builds can be pointed at a test server.
fn repo() -> String {
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("LIFELINE_UPDATE_REPO") {
        return url;
    }
    REPO.into()
}

fn curl(args: &[&str], url: &str, seconds: u64) -> Result<String, String> {
    let protocols = if repo().starts_with("http://") { "=http" } else { "=https" };
    let limit = seconds.to_string();
    // -q: ignore the user's own .curlrc.
    let base = ["-q", "-sS", "--fail", "--proto", protocols, "--proto-redir", protocols, "--max-time", &limit];
    match run(plat::curl().args(base).args(args).arg(url), Duration::from_secs(seconds + 5)) {
        Outcome::Answered(out) => Ok(out),
        Outcome::Failed(e) => Err(e.trim_start_matches("curl: ").to_string()),
        Outcome::TimedOut => Err("GitHub took too long to answer".into()),
        Outcome::Missing => Err("curl isn't installed".into()),
    }
}

/// The latest release: GitHub redirects /releases/latest to its tag.
fn latest() -> Result<Version, String> {
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let url = curl(&["-o", nowhere, "-w", "%{redirect_url}"], &format!("{}/releases/latest", repo()), 30)?;
    url.trim()
        .strip_prefix(&format!("{}/releases/tag/v", repo()))
        .and_then(Version::parse)
        .ok_or_else(|| format!("unexpected answer from GitHub ({})", url.trim()))
}

/// The checksum of `asset` in a SHA256SUMS.txt.
fn checksum(sums: &str, asset: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (sum, name) = l.split_once(char::is_whitespace)?;
        let ok = name.trim_start_matches([' ', '*']) == asset && sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
        ok.then(|| sum.to_ascii_lowercase())
    })
}

fn sha256(file: &Path) -> std::io::Result<String> {
    let hash = Sha256::digest(std::fs::read(file)?);
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// Looks for a newer version and downloads it. Takes a while: run it on its
/// own thread. Changes nothing about the installed Lifeline.
pub fn fetch() -> Result<Option<Ready>, String> {
    plat::can_install()?;
    let version = latest()?;
    if version <= Version::current() {
        return Ok(None);
    }
    let release = format!("{}/releases/download/v{version}", repo());
    // Uploaded last, so if it's there, so is the rest.
    let sums = curl(&["-L"], &format!("{release}/SHA256SUMS.txt"), 30)
        .map_err(|e| format!("version {version} isn't complete on GitHub yet ({e})"))?;
    let want = checksum(&sums, plat::ASSET).ok_or_else(|| format!("version {version} has no checksum for {}", plat::ASSET))?;

    let file = plat::download_path()?;
    let result = (|| {
        let path = file.to_str().ok_or("unusual characters in Lifeline's folder name")?;
        curl(&["-L", "--max-filesize", "50000000", "-o", path], &format!("{release}/{}", plat::ASSET), 300)?;
        if sha256(&file).map_err(|e| e.to_string())? != want {
            return Err("the download doesn't match its checksum".to_string());
        }
        let program = plat::unpack(&file)?;
        try_out(&program, version)?;
        Ok(Some(Ready { version, program }))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&file);
    }
    result
}

/// Runs the new program once: does it start on this machine, and is it what it
/// claims to be?
fn try_out(program: &Path, version: Version) -> Result<(), String> {
    match run(Command::new(program).arg("--version"), Duration::from_secs(20)) {
        Outcome::Answered(out) if out.trim() == format!("lifeline {version}") => Ok(()),
        Outcome::Answered(out) => Err(format!("the new program says it is \"{}\", not {version}", out.trim())),
        Outcome::Failed(e) => Err(format!("version {version} doesn't start on this machine: {e}")),
        Outcome::TimedOut | Outcome::Missing => Err(format!("version {version} doesn't start on this machine")),
    }
}

/// Left behind for the next start, so it can say what happened.
#[derive(Serialize, Deserialize)]
struct Note {
    from: Version,
    to: Version,
}

fn note_path() -> PathBuf {
    config::data_dir().join("update.json")
}

/// Puts the new version in place and starts it. After `Ok`, this copy has to
/// exit. After `Err`, the old version is still in place.
pub fn install(new: &Ready) -> Result<(), String> {
    let note = Note { from: Version::current(), to: new.version };
    let _ = std::fs::write(note_path(), serde_json::to_string(&note).unwrap_or_default());
    plat::install(&new.program).inspect_err(|_| {
        let _ = std::fs::remove_file(note_path());
    })
}

/// Called once when Lifeline starts: cleans up after an update, and returns
/// the versions (from, to) if one was just attempted.
pub fn finish() -> Option<(Version, Version)> {
    plat::clean_up();
    let note = std::fs::read_to_string(note_path()).ok()?;
    let _ = std::fs::remove_file(note_path());
    serde_json::from_str::<Note>(&note).ok().map(|n| (n.from, n.to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        let v = |s| Version::parse(s);
        assert!(v("1.10.0") > v("1.9.9"));
        assert!(v("2.0.0") > v("1.99.99"));
        assert_eq!(v("1.6.0").unwrap().to_string(), "1.6.0");
        for bad in ["", "1.6", "1.6.0.1", "1.6.0-rc1", "1.6.x", "+1.6.0", "1..0", "../../x"] {
            assert_eq!(v(bad), None, "{bad}");
        }
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn finds_the_right_checksum() {
        let a = "e003f5ed9c7b0fe5e1b14b4310527aba47cabed5db8890ff9a677022d443c38a";
        let b = "6d9cf04ed9c3944cf829be0a155ba10a25487ea47fce27939cff1881acd77de2";
        let sums = format!("{a}  Lifeline.exe\n{b} *lifeline-linux-arm64.tar.gz\nshort  other\n");
        assert_eq!(checksum(&sums, "Lifeline.exe").as_deref(), Some(a));
        assert_eq!(checksum(&sums, "lifeline-linux-arm64.tar.gz").as_deref(), Some(b));
        assert_eq!(checksum(&sums, "lifeline.exe"), None);
        assert_eq!(checksum(&sums, "other"), None);
        assert_eq!(checksum("Not Found", "Lifeline.exe"), None);
    }

    #[test]
    fn hashes_files() {
        let f = std::env::temp_dir().join(format!("lifeline-sha-{}", std::process::id()));
        std::fs::write(&f, "abc").unwrap();
        let sum = sha256(&f).unwrap();
        let _ = std::fs::remove_file(&f);
        assert_eq!(sum, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
