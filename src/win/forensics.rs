//! Windows evidence for `crate::forensics`: power, radios, the Wi-Fi link,
//! WLAN disconnect reasons, and the System event log.

use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Local};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_UNSPEC, SOCKADDR_IN};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetTickCount64;

use crate::forensics::{Disconnect, LinkFacts, Power, RadioFacts, SysEvent};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn power() -> Power {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() {
        return Power::default();
    }
    // BatteryFlag 128 = no battery, 255 = unknown.
    let has_battery = s.BatteryFlag != 128 && s.BatteryFlag != 255;
    if !has_battery {
        return Power::default();
    }
    Power {
        on_battery: match s.ACLineStatus {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        },
        percent: (s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent),
    }
}

pub fn boot_time_ms() -> i64 {
    let up = unsafe { GetTickCount64() } as i64;
    // Round to 10 s so the value doesn't jitter between calls.
    ((Local::now().timestamp_millis() - up) / 10_000) * 10_000
}

fn airplane_mode() -> Option<bool> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey("SYSTEM\\CurrentControlSet\\Control\\RadioManagement\\SystemRadioState")
        .ok()?;
    let v: u32 = key.get_value("").ok()?;
    Some(v == 1)
}

pub fn radio() -> RadioFacts {
    let mut f = RadioFacts::default();
    let _ = Radio::RequestAccessAsync().and_then(|op| op.join());
    let Ok(radios) = Radio::GetRadiosAsync().and_then(|op| op.join()) else {
        return f;
    };
    let mut any = false;
    let mut all_off = true;
    for r in radios {
        let state = r.State().ok();
        if state != Some(RadioState::Off) {
            all_off = false;
        }
        any = true;
        if r.Kind().ok() == Some(RadioKind::WiFi) {
            match state {
                Some(RadioState::Off) => f.off = true,
                Some(RadioState::Disabled) => f.hw_off = true,
                _ => {}
            }
        }
    }
    f.airplane = airplane_mode().unwrap_or(any && all_off && f.off);
    f
}

fn ipv4(sa: *const windows::Win32::Networking::WinSock::SOCKADDR) -> Option<[u8; 4]> {
    if sa.is_null() {
        return None;
    }
    unsafe {
        if (*sa).sa_family != AF_INET {
            return None;
        }
        let sin = &*(sa as *const SOCKADDR_IN);
        Some(sin.sin_addr.S_un.S_addr.to_ne_bytes())
    }
}

/// IP address and router of the adapter called `alias` (e.g. "Wi-Fi").
pub fn link(alias: &str) -> LinkFacts {
    let mut out = LinkFacts::default();
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    unsafe {
        let mut size: u32 = 32 * 1024;
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..3 {
            buf.resize((size as usize).div_ceil(8), 0);
            let p = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            match GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(p), &mut size) {
                0 => {
                    let mut cur = p as *const IP_ADAPTER_ADDRESSES_LH;
                    while !cur.is_null() {
                        let a = &*cur;
                        if a.FriendlyName.to_string().unwrap_or_default() == alias {
                            let mut u = a.FirstUnicastAddress;
                            while !u.is_null() {
                                if let Some(ip) = ipv4((*u).Address.lpSockaddr) {
                                    if ip[0] == 169 && ip[1] == 254 {
                                        out.self_assigned = true;
                                    } else {
                                        out.has_ip = true;
                                    }
                                }
                                u = (*u).Next;
                            }
                            let mut g = a.FirstGatewayAddress;
                            while !g.is_null() && out.gateway.is_none() {
                                if let Some(ip) = ipv4((*g).Address.lpSockaddr) {
                                    out.gateway = Some(format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]));
                                }
                                g = (*g).Next;
                            }
                            return out;
                        }
                        cur = a.Next;
                    }
                    return out;
                }
                111 => continue,
                _ => return out,
            }
        }
    }
    out
}

fn ping(ip: [u8; 4], timeout_ms: u32) -> bool {
    unsafe {
        let Ok(h) = IcmpCreateFile() else { return false };
        let data = *b"lifeline";
        let mut reply = [0u8; 256];
        let n = IcmpSendEcho(
            h,
            u32::from_ne_bytes(ip),
            data.as_ptr() as *const c_void,
            data.len() as u16,
            None,
            reply.as_mut_ptr() as *mut c_void,
            reply.len() as u32,
            timeout_ms,
        );
        let _ = IcmpCloseHandle(h);
        // ICMP_ECHO_REPLY.Status (offset 4) is 0 on success.
        n > 0 && u32::from_ne_bytes([reply[4], reply[5], reply[6], reply[7]]) == 0
    }
}

/// Whether the router answers: ping, or else any reply on a web/DNS port
/// (even "connection refused" proves it's there).
pub fn gateway_alive(gw: &str) -> bool {
    let Ok(ip) = gw.parse::<std::net::Ipv4Addr>() else { return false };
    if ping(ip.octets(), 1000) || ping(ip.octets(), 1000) {
        return true;
    }
    crate::forensics::tcp_alive(ip)
}

// ---- WLAN disconnect reasons ------------------------------------------------

static LAST_DISCONNECT: Mutex<Option<Disconnect>> = Mutex::new(None);
static WLAN: OnceLock<isize> = OnceLock::new();

fn reason_text(code: u32) -> String {
    let mut buf = [0u16; 512];
    let rc = unsafe { WlanReasonCodeToString(code, &mut buf, None) };
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    if rc == 0 && !s.is_empty() {
        s
    } else {
        format!("reason code {code:#x}")
    }
}

unsafe extern "system" fn on_wlan(data: *mut L2_NOTIFICATION_DATA, _ctx: *mut c_void) {
    if data.is_null() {
        return;
    }
    let d = &*data;
    if d.NotificationSource != WLAN_NOTIFICATION_SOURCE_ACM {
        return;
    }
    let code = d.NotificationCode as i32;
    let disconnected = code == wlan_notification_acm_disconnected.0 as i32;
    let failed = code == wlan_notification_acm_connection_attempt_fail.0 as i32;
    if !(disconnected || failed) || d.pData.is_null() {
        return;
    }
    let c = &*(d.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA);
    let code = c.wlanReasonCode;
    let mut reason = reason_text(code);
    if failed {
        reason = format!("couldn't reconnect: {reason}");
    }
    // WLAN_REASON_CODE_SUCCESS (0) on a plain "disconnected" means it was
    // asked for: by the user, an app, or the radio being switched off.
    let by_user = disconnected && code == 0;
    if by_user {
        reason = "disconnect requested on this PC".into();
    }
    if let Ok(mut g) = LAST_DISCONNECT.lock() {
        *g = Some(Disconnect { at: Local::now(), reason, by_user });
    }
}

/// Starts listening for Wi-Fi disconnect notifications (once).
pub fn watch_disconnects() {
    WLAN.get_or_init(|| unsafe {
        let mut negotiated = 0u32;
        let mut h = HANDLE::default();
        if WlanOpenHandle(2, None, &mut negotiated, &mut h) != 0 {
            return 0;
        }
        WlanRegisterNotification(h, WLAN_NOTIFICATION_SOURCE_ACM, true, Some(on_wlan), None, None, None);
        h.0 as isize // kept open for the life of the process
    });
}

/// The most recent disconnect reported in the last `within`.
pub fn last_disconnect(_dev: &str, within: Duration) -> Option<Disconnect> {
    let d = LAST_DISCONNECT.lock().ok()?.clone()?;
    let age = (Local::now() - d.at).to_std().unwrap_or_default();
    (age <= within).then_some(d)
}

// ---- System event log -------------------------------------------------------

fn attr<'a>(xml: &'a str, key: &str) -> Option<&'a str> {
    let i = xml.find(key)? + key.len();
    let q = xml[i..].chars().next()?;
    let rest = &xml[i + 1..];
    Some(&rest[..rest.find(q)?])
}

fn data<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<Data Name='{name}'>");
    let i = xml.find(&open)? + open.len();
    let rest = &xml[i..];
    Some(rest[..rest.find("</Data>")?].trim())
}

/// Shutdowns, crashes and sleeps the System log recorded since `since_ms`.
pub fn system_events(since_ms: i64) -> Vec<(i64, SysEvent)> {
    let age = (Local::now().timestamp_millis() - since_ms).max(60_000);
    let q = format!(
        "*[System[(EventID=41 or EventID=6008 or EventID=6006 or EventID=1074 or EventID=42 or EventID=107) and TimeCreated[timediff(@SystemTime) <= {age}]]]"
    );
    let Ok(out) = Command::new("wevtutil")
        .args(["qe", "System", &format!("/q:{q}"), "/f:xml", "/c:60"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut res = Vec::new();
    for ev in text.split("<Event ").skip(1) {
        let id: u32 = ev
            .split("<EventID")
            .nth(1)
            .and_then(|s| s.split('>').nth(1))
            .and_then(|s| s.split('<').next())
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let provider = attr(ev, "Provider Name=").unwrap_or("");
        let Some(t) = attr(ev, "SystemTime=").and_then(|t| DateTime::parse_from_rfc3339(t).ok()) else {
            continue;
        };
        let e = match (id, provider) {
            (41, p) if p.contains("Kernel-Power") => SysEvent::Unexpected,
            (6008, _) => SysEvent::Unexpected,
            (6006, _) => SysEvent::CleanStop,
            (42, p) if p.contains("Kernel-Power") => SysEvent::Sleep,
            (107, p) if p.contains("Kernel-Power") => SysEvent::Wake,
            (1074, _) => {
                // param1: "C:\...\program.exe (HOST)"; param5: "restart" / "power off".
                let by = data(ev, "param1").map(|p| {
                    let p = p.split(" (").next().unwrap_or(p);
                    p.rsplit('\\').next().unwrap_or(p).to_string()
                });
                let restart = data(ev, "param5").is_some_and(|k| k.to_ascii_lowercase().contains("restart"));
                SysEvent::Shutdown { by, restart }
            }
            _ => continue,
        };
        res.push((t.timestamp_millis(), e));
    }
    res.sort_by_key(|(t, _)| *t);
    res
}
