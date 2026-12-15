//! Wi-Fi control through native Windows APIs.
//!
//! * The radio toggle uses Windows.Devices.Radios, the same switch as the
//!   Wi-Fi tile in Quick Settings. It needs no admin rights.
//! * The WLAN API (wlanapi) reads the current network and reconnects to a
//!   saved profile explicitly, instead of waiting for Windows to get round to it.
//! * Restarting the adapter (disable/enable) is the heaviest option. It
//!   needs admin rights.

use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use windows::core::{GUID, PCWSTR};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::{ConvertInterfaceGuidToLuid, ConvertInterfaceLuidToAlias};
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows::Win32::NetworkManagement::WiFi::*;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, Default)]
pub struct WifiInfo {
    pub id: GUID, // interface GUID
    pub alias: String,       // e.g. "Wi-Fi": the name netsh wants
    pub description: String, // e.g. "Intel(R) Wi-Fi 6E AX211 160MHz"
    pub connected: bool,
    pub ssid: Option<String>,
    pub profile: Option<String>,
    /// Signal quality, 0–100.
    pub signal: Option<u8>,
}

struct Wlan(HANDLE);

impl Wlan {
    fn open() -> Option<Self> {
        let mut negotiated = 0u32;
        let mut h = HANDLE::default();
        let rc = unsafe { WlanOpenHandle(2, None, &mut negotiated, &mut h) };
        (rc == 0).then_some(Wlan(h))
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

fn alias_for(guid: &GUID) -> String {
    unsafe {
        let mut luid = NET_LUID_LH::default();
        if ConvertInterfaceGuidToLuid(guid, &mut luid).is_err() {
            return String::new();
        }
        let mut buf = [0u16; 257];
        if ConvertInterfaceLuidToAlias(&luid, &mut buf).is_err() {
            return String::new();
        }
        wide_to_string(&buf)
    }
}

/// The first Wi-Fi interface, preferring one that is connected.
pub fn primary() -> Option<WifiInfo> {
    let wlan = Wlan::open()?;
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    unsafe {
        if WlanEnumInterfaces(wlan.0, None, &mut list) != 0 || list.is_null() {
            return None;
        }
        let count = (*list).dwNumberOfItems as usize;
        let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), count);
        let mut found: Vec<WifiInfo> = Vec::new();
        for it in items {
            let mut info = WifiInfo {
                id: it.InterfaceGuid,
                alias: alias_for(&it.InterfaceGuid),
                description: wide_to_string(&it.strInterfaceDescription),
                connected: it.isState == wlan_interface_state_connected,
                ssid: None,
                profile: None,
                signal: None,
            };
            if info.connected {
                let mut size = 0u32;
                let mut data: *mut c_void = std::ptr::null_mut();
                let rc = WlanQueryInterface(
                    wlan.0,
                    &it.InterfaceGuid,
                    wlan_intf_opcode_current_connection,
                    None,
                    &mut size,
                    &mut data,
                    None,
                );
                if rc == 0 && !data.is_null() {
                    let attrs = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                    let prof = wide_to_string(&attrs.strProfileName);
                    if !prof.is_empty() {
                        info.profile = Some(prof);
                    }
                    info.signal = Some(attrs.wlanAssociationAttributes.wlanSignalQuality.min(100) as u8);
                    let s = &attrs.wlanAssociationAttributes.dot11Ssid;
                    let len = (s.uSSIDLength as usize).min(32);
                    if len > 0 {
                        info.ssid = Some(String::from_utf8_lossy(&s.ucSSID[..len]).into_owned());
                    }
                    WlanFreeMemory(data);
                }
            }
            found.push(info);
        }
        WlanFreeMemory(list as *const c_void);
        found.sort_by_key(|i| !i.connected);
        found.into_iter().next()
    }
}

/// Asks Windows to connect to a saved Wi-Fi profile right now.
pub fn connect_profile(guid: &GUID, profile: &str) -> Result<(), String> {
    let wlan = Wlan::open().ok_or("could not open the WLAN service")?;
    let wide: Vec<u16> = profile.encode_utf16().chain(Some(0)).collect();
    let params = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(wide.as_ptr()),
        pDot11Ssid: std::ptr::null_mut(),
        pDesiredBssidList: std::ptr::null_mut(),
        dot11BssType: dot11_BSS_type_any,
        dwFlags: 0,
    };
    let rc = unsafe { WlanConnect(wlan.0, guid, &params, None) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("WlanConnect failed (code {rc})"))
    }
}

/// Drops the current Wi-Fi association. Used when the radio API is unavailable.
pub fn disconnect(guid: &GUID) -> Result<(), String> {
    let wlan = Wlan::open().ok_or("could not open the WLAN service")?;
    let rc = unsafe { WlanDisconnect(wlan.0, guid, None) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("WlanDisconnect failed (code {rc})"))
    }
}

fn wifi_radios() -> Result<Vec<Radio>, String> {
    let access = Radio::RequestAccessAsync().and_then(|op| op.join()).map_err(|e| format!("radio access: {e}"))?;
    if access != RadioAccessStatus::Allowed {
        return Err(format!("Windows denied radio access ({access:?})"));
    }
    let radios = Radio::GetRadiosAsync().and_then(|op| op.join()).map_err(|e| format!("radio list: {e}"))?;
    let wifi: Vec<Radio> = radios.into_iter().filter(|r| r.Kind().ok() == Some(RadioKind::WiFi)).collect();
    if wifi.is_empty() {
        return Err("no Wi-Fi radio found".into());
    }
    Ok(wifi)
}

fn set_radio(on: bool) -> Result<(), String> {
    let state = if on { RadioState::On } else { RadioState::Off };
    for r in wifi_radios()? {
        let res = r.SetStateAsync(state).and_then(|op| op.join()).map_err(|e| format!("set radio: {e}"))?;
        if res != RadioAccessStatus::Allowed {
            return Err(format!("Windows refused to switch the Wi-Fi radio ({res:?})"));
        }
    }
    Ok(())
}

/// Describes the Wi-Fi radios Lifeline can control (for diagnostics).
pub fn radio_access() -> Result<Vec<String>, String> {
    Ok(wifi_radios()?
        .iter()
        .map(|r| format!("{} ({:?})", r.Name().map(|n| n.to_string_lossy()).unwrap_or_default(), r.State().ok()))
        .collect())
}

/// Whether the Wi-Fi radio is currently switched off.
pub fn radio_is_off() -> bool {
    wifi_radios()
        .map(|rs| rs.iter().any(|r| r.State().ok() == Some(RadioState::Off)))
        .unwrap_or(false)
}

/// Turns Wi-Fi off, waits, then turns it back on, like clicking the Wi-Fi
/// tile twice. Makes sure the radio ends up on.
pub fn toggle_radio(off_for: Duration) -> Result<(), String> {
    set_radio(false)?;
    std::thread::sleep(off_for);
    let mut last = Ok(());
    for _ in 0..3 {
        last = set_radio(true);
        if last.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    last
}

/// Turns the radio on (used as a safety net).
pub fn ensure_radio_on() {
    let _ = set_radio(true);
}

/// Disables and re-enables the network adapter. Needs admin.
pub fn restart_adapter(alias: &str, off_for: Duration) -> Result<(), String> {
    let run = |state: &str| -> Result<(), String> {
        let out = Command::new("netsh")
            .args(["interface", "set", "interface", &format!("name={alias}"), &format!("admin={state}")])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
    };
    run("disabled")?;
    std::thread::sleep(off_for);
    let mut res = run("enabled");
    if res.is_err() {
        std::thread::sleep(Duration::from_secs(2));
        res = run("enabled");
    }
    res
}
