//! Installing a new version on Windows. A running .exe can't be overwritten,
//! but it can be renamed: move it aside, put the new one in its place, start
//! that and exit. The path stays the same, so "Start with Windows" and
//! shortcuts keep working.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

pub const ASSET: &str = "Lifeline.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Whether the app window is open, so the new version can open it again.
pub static WINDOW_OPEN: AtomicBool = AtomicBool::new(false);

/// Windows' own curl, by its full path: a curl.exe next to Lifeline.exe (which
/// often lives in Downloads) must not be picked up instead.
pub fn curl() -> Command {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    let mut c = Command::new(PathBuf::from(String::from_utf16_lossy(&buf[..len.min(260)])).join("curl.exe"));
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

/// Lifeline.exe -> Lifeline.new.exe / Lifeline.old.exe
fn sibling(exe: &Path, tag: &str) -> PathBuf {
    exe.with_extension(format!("{tag}.exe"))
}

pub fn download_path() -> Result<PathBuf, String> {
    Ok(sibling(&exe()?, "new"))
}

pub fn can_install() -> Result<(), String> {
    let probe = download_path()?;
    let folder = probe.parent().unwrap_or(Path::new("")).display().to_string();
    std::fs::File::create(&probe).map_err(|e| format!("can't write to {folder}: {e}"))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

pub fn unpack(file: &Path) -> Result<PathBuf, String> {
    Ok(file.to_path_buf())
}

/// Swaps `new` in for `exe`, keeping the old one beside it.
fn swap(exe: &Path, new: &Path) -> std::io::Result<()> {
    let old = sibling(exe, "old");
    std::fs::rename(exe, &old)?;
    std::fs::rename(new, exe).inspect_err(|_| {
        let _ = std::fs::rename(&old, exe);
    })
}

pub fn install(program: &Path) -> Result<(), String> {
    let exe = exe()?;
    swap(&exe, program).map_err(|e| format!("couldn't replace {}: {e}", exe.display()))?;
    let mut c = Command::new(&exe);
    c.args(["--after-update", &std::process::id().to_string()]);
    if !WINDOW_OPEN.load(Ordering::SeqCst) {
        c.arg("--tray");
    }
    c.spawn().map(|_| ()).map_err(|e| {
        let _ = std::fs::rename(&exe, program);
        let _ = std::fs::rename(sibling(&exe, "old"), &exe);
        format!("couldn't start the new version: {e}")
    })
}

/// The new version waits here until the old one is gone, because only one
/// Lifeline may run at a time.
pub fn wait_for_old_version() {
    let pid = std::env::args().skip_while(|a| a != "--after-update").nth(1).and_then(|p| p.parse().ok());
    let Some(pid) = pid else { return };
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, Duration::from_secs(30).as_millis() as u32);
            let _ = CloseHandle(h);
        }
    }
}

pub fn clean_up() {
    if let Ok(exe) = exe() {
        let _ = std::fs::remove_file(sibling(&exe, "old"));
        let _ = std::fs::remove_file(sibling(&exe, "new"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_files_and_undoes_a_failed_swap() {
        let dir = std::env::temp_dir().join(format!("lifeline-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Lifeline.exe");
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        std::fs::write(&exe, "one").unwrap();
        std::fs::write(sibling(&exe, "old"), "zero").unwrap();

        assert!(swap(&exe, &sibling(&exe, "new")).is_err()); // nothing downloaded
        assert_eq!(read(&exe), "one");

        std::fs::write(sibling(&exe, "new"), "two").unwrap();
        swap(&exe, &sibling(&exe, "new")).unwrap();
        assert_eq!((read(&exe), read(&dir.join("Lifeline.old.exe"))), ("two".into(), "one".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
