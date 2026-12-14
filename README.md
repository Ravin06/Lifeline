<p align="center">
  <img src="assets/banner.svg" alt="Lifeline" width="100%">
</p>

<p align="center">
  <a href="https://github.com/Ravin06/Lifeline/releases/latest"><img alt="Download" src="https://img.shields.io/github/v/release/Ravin06/Lifeline?style=for-the-badge&label=download&color=10B981&labelColor=0B0F17"></a>
  <a href="https://github.com/Ravin06/Lifeline/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/Ravin06/Lifeline/build.yml?style=for-the-badge&labelColor=0B0F17"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-3B82F6?style=for-the-badge&labelColor=0B0F17&logo=windows11&logoColor=white">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-native-F59E0B?style=for-the-badge&labelColor=0B0F17&logo=rust&logoColor=white">
  <a href="LICENSE"><img alt="MIT" src="https://img.shields.io/badge/license-MIT-8B5CF6?style=for-the-badge&labelColor=0B0F17"></a>
</p>

<p align="center">
  <b>A tiny tray app that watches your connection and revives your Wi-Fi when it drops,<br>
  retrying until the network lets you back in, so your machine never goes dark on Tailscale.</b>
</p>

<p align="center">
  <img src="assets/overview.png" alt="Lifeline overview" width="92%">
</p>

---

## Why

You're away from home, open Tailscale, and your PC shows as **offline**. The Wi-Fi
dropped, and Windows didn't reconnect: some networks refuse you for 20–30 minutes
before they let you back in. Nobody is home to click the Wi-Fi button, so the
machine stays unreachable until you get back.

**Lifeline clicks that button for you.** It notices the drop within seconds and
switches Wi-Fi off and on. If the network still won't let you in, it tries again
every 30 seconds, for as long as it takes. When the connection returns,
Tailscale reconnects on its own.

## Features

<table>
<tr>
<td width="50%" valign="top">

### ⚡ Notices drops right away
Windows tells Lifeline the moment the network changes, so it reacts immediately
instead of waiting for the next scheduled check.

### 🎯 Checks that ping can't match
Parallel probes: TCP connects to `1.1.1.1` / `8.8.8.8` / `9.9.9.9` on port 443
(networks often block ping, but almost never these), DNS, Microsoft's own connectivity check (which also
spots Wi-Fi login pages), and **Tailscale's control server**.

### 🛡️ No false alarms
One lost packet never resets your Wi-Fi. Lifeline re-checks a few seconds
later before it acts.

</td>
<td width="50%" valign="top">

### 🔁 Keeps retrying
Each attempt switches the Wi-Fi radio off and on (the same switch as Quick Settings, so no admin
rights needed), reconnects to the last network that worked, then waits for the internet.
Run as admin and every 3rd attempt also restarts the whole adapter.

### 🫀 Lives in the tray
A heartbeat icon that changes colour, and animates while it's reviving.
Windows notifications tell you when the connection drops and when it's back.

### 📊 A real dashboard
A native window with live latency, uptime, recoveries and downtime by hour,
drawn with [Bklit UI](https://bklit.com) charts.

</td>
</tr>
</table>

## The tray icon

<p align="center"><img src="assets/tray-states.png" alt="Tray icon states" width="680"></p>

| | State | What it means |
|---|---|---|
| 🟢 | **Online** | Every check is passing. |
| 🟡 | **Limited** | Connected, but DNS is broken or the network wants a sign-in. |
| 🟣 | **Reviving** | Switching Wi-Fi off and on right now (the icon animates). |
| 🔴 | **Offline** | Still down. Retrying every 30 s. |
| ⚪ | **Paused** | You paused it. Lifeline won't touch your Wi-Fi. |

Left-click the icon to open the dashboard. Right-click it for quick actions.

## How it works

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Online
    Online --> Suspect: a check fails
    Suspect --> Online: re-check passes
    Suspect --> Reviving: fails again
    Reviving --> Online: connection is back ✅
    Reviving --> Offline: still down
    Offline --> Reviving: every 30 s
    Offline --> Online: network change and check passes
```

**One revive attempt:**

1. Switch the Wi-Fi radio **off**, wait 3 s, switch it **on**. This uses `Windows.Devices.Radios`, the same API as the Quick Settings tile.
2. If Windows hasn't reconnected, ask it to join the **last network that worked** (`WlanConnect`).
3. Watch for up to ~25 s for the internet to come back.
4. Every 3rd attempt, if running as administrator, **restart the adapter** instead (`netsh interface set interface`).

Lifeline always makes sure the radio ends up **on**, even if a step fails.

## Screenshots

<table>
<tr>
<td><img src="assets/offline.png" alt="Offline and retrying"></td>
<td><img src="assets/activity.png" alt="Activity log"></td>
</tr>
<tr>
<td align="center"><sub>Offline and retrying: the whole UI turns red</sub></td>
<td align="center"><sub>Every outage and every action, logged</sub></td>
</tr>
<tr>
<td colspan="2"><img src="assets/settings.png" alt="Settings"></td>
</tr>
<tr>
<td colspan="2" align="center"><sub>Settings apply on the next check, with no restart</sub></td>
</tr>
</table>

<sub>Screenshots use the UI's built-in demo data.</sub>

## Install

1. Download **`Lifeline.exe`** from the [latest release](https://github.com/Ravin06/Lifeline/releases/latest).
   It's a single file, with no installer.
2. Run it. The dashboard opens and a heartbeat appears in the tray.
3. Under **Settings**, turn on **Start with Windows**. From then on Lifeline starts silently in the tray (`--tray`) each time you sign in.

> [!TIP]
> If you want the adapter-restart escalation, start Lifeline as administrator.
> For example, create a Task Scheduler task with *Run with highest privileges*
> that runs `Lifeline.exe --tray` at log on.

Requires Windows 10 or 11 with the WebView2 runtime. Windows 11 includes it, and
most Windows 10 PCs already have it.

## Configuration

You can change everything from the **Settings** tab. The same values live in
`%LOCALAPPDATA%\Lifeline\config.toml`, which reloads automatically when it changes.

| Setting | Default | What it does |
|---|---|---|
| `check_interval_secs` | `15` | How often to check while online |
| `retry_interval_secs` | `30` | How often to revive Wi-Fi while offline |
| `failures_before_recovery` | `2` | Failed checks in a row before acting |
| `settle_secs` | `20` | How long to wait for Wi-Fi to come back after a revive |
| `probe_timeout_ms` | `3000` | Timeout for each probe |
| `tcp_targets` | Cloudflare, Google, Quad9 `:443` | Any one answering counts as online |
| `check_tailscale` | `true` | Also check `controlplane.tailscale.com` |
| `adapter_reset_every` | `3` | Every Nth attempt restarts the adapter (admin only, `0` = never) |
| `notifications` | `true` | Windows notifications for drops and recoveries |

The data folder also holds `lifeline.log`. Run `Lifeline.exe --diagnose` for a
read-only self-test: it writes `diagnose.txt` and never touches your Wi-Fi.

## FAQ

<details>
<summary><b>Will it fight me if I turn Wi-Fi off on purpose?</b></summary>
<br>
While it's online, Lifeline never touches Wi-Fi. It only acts once the internet has been
unreachable for two checks in a row. If you want Wi-Fi off for a while, click
<b>Pause</b> in the tray menu or the dashboard.
</details>

<details>
<summary><b>What about Wi-Fi login pages (captive portals)?</b></summary>
<br>
Lifeline detects them and sends you a notification instead of toggling Wi-Fi, since toggling
won't sign you in.
</details>

<details>
<summary><b>Does it work over Ethernet?</b></summary>
<br>
It monitors any connection. The revive step is Wi-Fi specific: without a Wi-Fi
adapter, Lifeline logs the outage but doesn't toggle anything.
</details>

<details>
<summary><b>How heavy is it?</b></summary>
<br>
In the tray it's a native Rust process that idles between checks. The dashboard is
a WebView2 window that only exists while it's open: closing it frees the WebView.
</details>

## Building from source

```powershell
# 1. The UI (React + Bklit charts) is bundled into one HTML file
cd ui
pnpm install
pnpm build
cd ..

# 2. Lifeline itself (the UI is compiled into the exe)
cargo build --release
# -> target/release/lifeline.exe
```

On the MSVC toolchain, WebView2 is linked statically, so the result is one self-contained `.exe`.
You can cross-compile from Linux/WSL with `--target x86_64-pc-windows-gnu` (mingw-w64), but that build
needs `WebView2Loader.dll` next to the exe.

<details>
<summary><b>Project layout</b></summary>

```
src/
  main.rs       tray icon, menu, event loop, window wiring
  watchdog.rs   the state machine: check → suspect → revive → retry
  probe.rs      parallel TCP / DNS / HTTP / Tailscale probes
  wifi.rs       Wi-Fi radio toggle (WinRT), WLAN API, adapter restart
  sys.rs        autostart, notifications, single instance, network-change events
  window.rs     the WebView2 app window + IPC
  art.rs        procedural icon art (also used by build.rs for the .exe icon)
  config.rs     config.toml
ui/             React + Tailwind + shadcn/ui + Bklit charts → dist/index.html
```
</details>

## Built with

[Rust](https://www.rust-lang.org) ·
[tao](https://github.com/tauri-apps/tao) + [wry](https://github.com/tauri-apps/wry) ·
[tray-icon](https://github.com/tauri-apps/tray-icon) ·
[windows-rs](https://github.com/microsoft/windows-rs) ·
[React](https://react.dev) ·
[Tailwind CSS](https://tailwindcss.com) ·
[shadcn/ui](https://ui.shadcn.com) ·
[Bklit UI](https://bklit.com) charts

## License

[MIT](LICENSE)
