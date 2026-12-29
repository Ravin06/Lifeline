//! Small Windows integrations: single instance, admin check, start with
//! Windows, notifications, opening files, and instant network-change events.

use std::ffi::c_void;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::Sender;
use std::sync::OnceLock;

use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{
    NotifyIpInterfaceChange, NotifyNetworkConnectivityHintChange, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
};
use windows::Win32::Networking::WinSock::{AF_UNSPEC, NL_NETWORK_CONNECTIVITY_HINT};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
};
use windows::Win32::UI::Shell::IsUserAnAdmin;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APP_NAME: &str = "Lifeline";
pub const APP_ID: &str = "Lifeline.NetworkWatchdog";

/// Debug builds only: run beside the installed Lifeline for testing, without
/// touching its lock, its autostart entry or its notification settings.
fn sandboxed() -> bool {
    cfg!(debug_assertions) && std::env::var_os("LIFELINE_SANDBOX").is_some()
}

/// Returns false if another copy of Lifeline is already running.
pub fn claim_single_instance() -> bool {
    unsafe {
        // The handle is kept open for the life of the process on purpose.
        let name = if sandboxed() { w!("Local\\LifelineSandbox") } else { w!("Local\\LifelineNetworkWatchdog") };
        let _ = CreateMutexW(None, true, name);
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

const SHOW_EVENT: windows::core::PCWSTR = w!("Local\\LifelineShowWindow");

/// Tells the running copy of Lifeline to show its window.
pub fn signal_show_window() {
    unsafe {
        if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, SHOW_EVENT) {
            let _ = SetEvent(h);
        }
    }
}

/// Calls `f` whenever another launch of Lifeline asks for the window.
pub fn listen_for_show_window(f: impl Fn() + Send + 'static) {
    if sandboxed() {
        return;
    }
    std::thread::spawn(move || unsafe {
        let Ok(h) = CreateEventW(None, false, false, SHOW_EVENT) else { return };
        loop {
            WaitForSingleObject(h, INFINITE);
            f();
        }
    });
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

fn exe_command() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!("\"{}\" --tray", exe.display())
}

pub fn autostart_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(APP_NAME))
        .is_ok()
}

pub fn set_autostart(on: bool) -> std::io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
    if on {
        key.set_value(APP_NAME, &exe_command())
    } else {
        match key.delete_value(APP_NAME) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }
}

/// If autostart is on but points at an older location of the exe, update it.
pub fn refresh_autostart_path() {
    if sandboxed() {
        return;
    }
    if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN_KEY) {
        if let Ok(v) = k.get_value::<String, _>(APP_NAME) {
            if v != exe_command() {
                let _ = set_autostart(true);
            }
        }
    }
}

/// Registers an AppUserModelID so notifications show "Lifeline" with its
/// own icon instead of "Windows PowerShell".
pub fn register_notification_identity(icon_path: &Path) {
    if sandboxed() {
        return;
    }
    if let Ok((key, _)) =
        RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
    {
        let _ = key.set_value("DisplayName", &APP_NAME);
        let _ = key.set_value("IconUri", &icon_path.display().to_string());
    }
}

pub fn notify(title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        let _ = tauri_winrt_notification::Toast::new(APP_ID).title(&title).text1(&body).show();
    });
}

pub fn open_in_notepad(path: &Path) {
    let _ = Command::new("notepad").arg(path).spawn();
}

// ---- instant network change notifications ---------------------------------

static NET_TX: OnceLock<Sender<()>> = OnceLock::new();

unsafe extern "system" fn on_hint(_ctx: *const c_void, _hint: NL_NETWORK_CONNECTIVITY_HINT) {
    if let Some(tx) = NET_TX.get() {
        let _ = tx.send(());
    }
}

unsafe extern "system" fn on_iface(_ctx: *const c_void, _row: *const MIB_IPINTERFACE_ROW, _t: MIB_NOTIFICATION_TYPE) {
    if let Some(tx) = NET_TX.get() {
        let _ = tx.send(());
    }
}

/// Calls `tx` whenever Windows reports a network change (link up/down,
/// connectivity level changed, and so on), so Lifeline can check right away
/// instead of waiting for the next scheduled check.
pub fn watch_network_changes(tx: Sender<()>) {
    if NET_TX.set(tx).is_err() {
        return;
    }
    unsafe {
        let mut h1 = HANDLE::default();
        let _ = NotifyNetworkConnectivityHintChange(Some(on_hint), None, 0, &mut h1);
        let mut h2 = HANDLE::default();
        let _ = NotifyIpInterfaceChange(AF_UNSPEC, Some(on_iface), None, 0, &mut h2);
        // The handles stay registered for the life of the process.
    }
}
