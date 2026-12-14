//! Finds an active VPN (ProtonVPN, WireGuard, OpenVPN, Mullvad, corporate
//! clients, ...), so the watchdog can tell "the VPN tunnel is reconnecting"
//! apart from "Wi-Fi is down", and give the VPN time instead of pulling the
//! network out from under it.
//!
//! Tailscale and ZeroTier are deliberately not counted: they sit beside the
//! normal internet connection rather than carrying all of it.

/// Adapter names or descriptions that mean "VPN tunnel".
#[cfg_attr(not(windows), allow(dead_code))]
const VPN_HINTS: &[&str] = &[
    "vpn", "wireguard", "wintun", "openvpn", "tap-windows", "proton", "nordlynx", "mullvad", "anyconnect",
    "globalprotect", "pangp", "fortinet", "forticlient", "sonicwall", "juniper", "pulse secure", "zscaler",
    "cloudflare warp", "windscribe", "surfshark", "ikev2", "l2tp", "pptp", "sstp",
];

/// Virtual adapters that are not internet-carrying VPNs.
const IGNORE_HINTS: &[&str] = &[
    "tailscale", "zerotier", "hyper-v", "vethernet", "vmware", "virtualbox", "loopback", "wsl", "bluetooth",
    "npcap", "teredo", "isatap", "6to4", "ip-https", "docker", "wan miniport",
];

/// Linux interface-name prefixes for VPN tunnels. `pvpn` covers ProtonVPN's
/// kill-switch interfaces, which block the internet while the VPN is down.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const LINUX_PREFIXES: &[&str] =
    &["tun", "tap", "wg", "ppp", "proton", "pvpn", "nordlynx", "nordtun", "ipsec", "vti", "mullvad", "cscotun", "gpd"];

fn has(text: &str, hints: &[&str]) -> bool {
    hints.iter().any(|h| text.contains(h))
}

/// Classifies a network adapter by its name and description (Windows), or
/// interface name (Linux). `virtual_tunnel` is true when the OS itself
/// reports it as a tunnel/virtual adapter (Wintun, PPP).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn looks_like_vpn(name: &str, description: &str, virtual_tunnel: bool) -> bool {
    let text = format!("{name} {description}").to_lowercase();
    if has(&text, IGNORE_HINTS) {
        return false;
    }
    virtual_tunnel || has(&text, VPN_HINTS)
}

#[cfg(target_os = "linux")]
pub fn looks_like_vpn_iface(iface: &str) -> bool {
    let i = iface.to_lowercase();
    !has(&i, IGNORE_HINTS) && LINUX_PREFIXES.iter().any(|p| i.starts_with(p))
}

/// The display name of the active VPN, if any.
#[cfg(windows)]
pub fn active() -> Option<String> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::AF_UNSPEC;

    const IF_TYPE_PPP: u32 = 23;
    const IF_TYPE_PROP_VIRTUAL: u32 = 53;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;

    unsafe {
        let mut size: u32 = 32 * 1024;
        let mut buf: Vec<u64> = Vec::new(); // u64 for alignment
        for _ in 0..3 {
            buf.resize((size as usize).div_ceil(8), 0);
            let p = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            match GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(p), &mut size) {
                0 => {
                    let mut cur = p as *const IP_ADAPTER_ADDRESSES_LH;
                    while !cur.is_null() {
                        let a = &*cur;
                        if a.OperStatus == IfOperStatusUp {
                            let name = a.FriendlyName.to_string().unwrap_or_default();
                            let desc = a.Description.to_string().unwrap_or_default();
                            let virt = a.IfType == IF_TYPE_PPP || a.IfType == IF_TYPE_PROP_VIRTUAL;
                            if looks_like_vpn(&name, &desc, virt) {
                                return Some(if name.is_empty() { desc } else { name });
                            }
                        }
                        cur = a.Next;
                    }
                    return None;
                }
                111 => continue, // ERROR_BUFFER_OVERFLOW: `size` now holds what's needed
                _ => return None,
            }
        }
        None
    }
}

/// The display name of the active VPN, if any: a NetworkManager VPN or
/// WireGuard connection, or else any tunnel interface that is up.
#[cfg(target_os = "linux")]
pub fn active() -> Option<String> {
    use std::process::Command;
    if let Ok(out) = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-f", "NAME,TYPE,DEVICE", "connection", "show", "--active"])
        .output()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            // NAME may contain escaped colons; TYPE and DEVICE never do.
            let mut parts = line.rsplitn(3, ':');
            let (dev, kind, name) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let name = name.replace("\\:", ":");
            let is_vpn_type = matches!(kind, "vpn" | "wireguard") || kind.ends_with(".vpn");
            if (is_vpn_type || (kind == "tun" && looks_like_vpn_iface(dev))) && !has(&format!("{name} {dev}").to_lowercase(), IGNORE_HINTS) {
                return Some(name);
            }
        }
    }
    let entries = std::fs::read_dir("/sys/class/net").ok()?;
    for e in entries.flatten() {
        let iface = e.file_name().to_string_lossy().to_string();
        if !looks_like_vpn_iface(&iface) {
            continue;
        }
        let flags = std::fs::read_to_string(e.path().join("flags")).unwrap_or_default();
        let up = u32::from_str_radix(flags.trim().trim_start_matches("0x"), 16).is_ok_and(|f| f & 1 == 1);
        if up {
            return Some(iface);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_windows_adapters() {
        assert!(looks_like_vpn("ProtonVPN", "ProtonVPN Tunnel", true));
        assert!(looks_like_vpn("Ethernet 3", "TAP-ProtonVPN Windows Adapter V9", false));
        assert!(looks_like_vpn("Local Area Connection", "TAP-Windows Adapter V9", false));
        assert!(looks_like_vpn("wg0", "WireGuard Tunnel", true));
        assert!(looks_like_vpn("Mullvad", "Mullvad Tunnel", false));
        assert!(!looks_like_vpn("Tailscale", "Tailscale Tunnel", true));
        assert!(!looks_like_vpn("vEthernet (WSL)", "Hyper-V Virtual Ethernet Adapter", false));
        assert!(!looks_like_vpn("Wi-Fi", "Intel(R) Wi-Fi 6E AX211 160MHz", false));
        assert!(!looks_like_vpn("Ethernet", "Realtek PCIe GbE Family Controller", false));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn classifies_linux_interfaces() {
        for i in ["tun0", "wg0", "proton0", "pvpnksintrf0", "ppp0", "nordlynx"] {
            assert!(looks_like_vpn_iface(i), "{i}");
        }
        for i in ["tailscale0", "wlan0", "wlP9s9", "enp1s0", "docker0", "lo", "virbr0"] {
            assert!(!looks_like_vpn_iface(i), "{i}");
        }
    }
}
