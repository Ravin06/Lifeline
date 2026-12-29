//! Tailscale on Windows: `tailscale.exe`, its Windows service and its tray app.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, ERROR_SERVICE_DOES_NOT_EXIST};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus, StartServiceW, SC_HANDLE,
    SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS,
    SERVICE_STATUS_CURRENT_STATE, SERVICE_STOP, SERVICE_STOPPED,
};
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;

use crate::tailscale::Service;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SERVICE_KEY: &str = r"SYSTEM\CurrentControlSet\Services\Tailscale";
const START_AUTOMATIC: u32 = 2;

/// The program in a service's command line, which may be quoted and may be
/// followed by arguments.
fn program(image_path: &str) -> &str {
    let s = image_path.trim();
    match s.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        None => s.to_ascii_lowercase().find(".exe").map_or(s, |i| &s[..i + 4]),
    }
}

/// tailscale.exe, next to the service's own program. Never searched for in
/// PATH or the current folder, where something else could pose as it.
fn exe() -> Option<PathBuf> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(SERVICE_KEY).ok()?;
    let image: String = key.get_value("ImagePath").ok()?;
    let path = Path::new(program(&image)).parent()?.join("tailscale.exe");
    (path.is_absolute() && path.is_file()).then_some(path)
}

pub fn command() -> Option<Command> {
    let mut c = Command::new(exe()?);
    c.creation_flags(CREATE_NO_WINDOW);
    Some(c)
}

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn open(access: u32) -> windows::core::Result<Handle> {
    unsafe {
        let manager = Handle(OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?);
        OpenServiceW(manager.0, w!("Tailscale"), access).map(Handle)
    }
}

fn state(h: &Handle) -> windows::core::Result<SERVICE_STATUS_CURRENT_STATE> {
    let mut s = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(h.0, &mut s)? };
    Ok(s.dwCurrentState)
}

pub fn service() -> Service {
    let h = match open(SERVICE_QUERY_STATUS) {
        Ok(h) => h,
        Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => return Service::Missing,
        Err(_) => return Service::Running, // can't tell: ask the client itself
    };
    match state(&h) {
        Ok(SERVICE_STOPPED) => {
            let start: Option<u32> = RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey(SERVICE_KEY)
                .and_then(|k| k.get_value("Start"))
                .ok();
            if start.is_none_or(|s| s == START_AUTOMATIC) {
                Service::Stopped
            } else {
                Service::Disabled
            }
        }
        _ => Service::Running,
    }
}

/// Whether Tailscale's tray app runs, for any user.
pub fn app_running() -> Option<bool> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut more = Process32FirstW(snap, &mut p).is_ok();
        while more && !found {
            let len = p.szExeFile.iter().position(|&c| c == 0).unwrap_or(p.szExeFile.len());
            found = String::from_utf16_lossy(&p.szExeFile[..len]).eq_ignore_ascii_case("tailscale-ipn.exe");
            more = Process32NextW(snap, &mut p).is_ok();
        }
        let _ = CloseHandle(snap);
        Some(found)
    }
}

fn wait_for(h: &Handle, want: SERVICE_STATUS_CURRENT_STATE, timeout: Duration) -> Result<(), String> {
    let t = Instant::now();
    loop {
        if state(h).map_err(|e| e.message())? == want {
            return Ok(());
        }
        if t.elapsed() > timeout {
            let what = if want == SERVICE_RUNNING { "start" } else { "stop" };
            return Err(format!("the service didn't {what} within {}s", timeout.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn start_with(h: &Handle) -> Result<(), String> {
    unsafe { StartServiceW(h.0, None) }.map_err(|e| e.message())?;
    wait_for(h, SERVICE_RUNNING, Duration::from_secs(30))
}

/// Any user may do this: Tailscale's installer allows it.
pub fn start() -> Result<(), String> {
    start_with(&open(SERVICE_QUERY_STATUS | SERVICE_START).map_err(|e| e.message())?)
}

/// Needs admin.
pub fn restart() -> Result<(), String> {
    let h = open(SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP).map_err(|e| e.message())?;
    let mut s = SERVICE_STATUS::default();
    unsafe { ControlService(h.0, SERVICE_CONTROL_STOP, &mut s) }.map_err(|e| e.message())?;
    wait_for(&h, SERVICE_STOPPED, Duration::from_secs(30))?;
    start_with(&h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_in_a_service_command_line() {
        let want = r"C:\Program Files\Tailscale\tailscaled.exe";
        assert_eq!(program(&format!("\"{want}\"")), want);
        assert_eq!(program(&format!("\"{want}\" --port 1")), want);
        assert_eq!(program(&format!("{want} --port 1")), want);
        assert_eq!(program(want), want);
    }
}
