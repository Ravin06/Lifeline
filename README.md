<p align="center">
  <img src="assets/banner.svg" alt="Lifeline" width="100%">
</p>

<p align="center">
  <a href="https://github.com/Ravin06/Lifeline/releases/latest"><img alt="Download" src="https://img.shields.io/github/v/release/Ravin06/Lifeline?style=for-the-badge&label=download&color=10B981&labelColor=0B0F17"></a>
  <a href="https://github.com/Ravin06/Lifeline/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/Ravin06/Lifeline/build.yml?style=for-the-badge&labelColor=0B0F17"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-3B82F6?style=for-the-badge&labelColor=0B0F17&logo=windows11&logoColor=white">
  <img alt="Linux arm64 / x86_64" src="https://img.shields.io/badge/Linux-arm64%20%7C%20x86__64-76B900?style=for-the-badge&labelColor=0B0F17&logo=linux&logoColor=white">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-native-F59E0B?style=for-the-badge&labelColor=0B0F17&logo=rust&logoColor=white">
  <a href="LICENSE"><img alt="MIT" src="https://img.shields.io/badge/license-MIT-8B5CF6?style=for-the-badge&labelColor=0B0F17"></a>
</p>

<p align="center">
  <b>A tiny watchdog that watches your connection and revives your Wi-Fi when it drops,<br>
  retrying until the network lets you back in, so your machine never goes dark on Tailscale.</b><br>
  <sub>Windows tray app · Linux systemd service (built for the <b>NVIDIA DGX Spark</b>) · same dashboard on both</sub>
</p>

<p align="center">
  <img src="assets/overview.png" alt="Lifeline overview" width="92%">
</p>

---

## Why

You're away from home, open Tailscale, and your PC (or your DGX Spark) shows as **offline**. The Wi-Fi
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

### 🔗 Watches Tailscale itself
Wi-Fi can be fine while Tailscale on the machine isn't. Lifeline asks the Tailscale client
whether it's really connected, and tells you what's wrong: service stopped, frozen, stuck, login expired,
turned off, or its app closed. It starts a stopped service, and as admin or root restarts a stuck one.
It also warns you a week before the login expires.

### 🛡️ No false alarms
One lost packet never resets your Wi-Fi. Lifeline re-checks a few seconds
later before it acts. With a **VPN** on (ProtonVPN, WireGuard, Mullvad…) it lets the VPN
reconnect first instead of pulling Wi-Fi out from under it.

</td>
<td width="50%" valign="top">

### 🔁 Keeps retrying
Each attempt switches the Wi-Fi radio off and on (the same switch as Quick Settings, so no admin
rights needed), reconnects to the last network that worked, then waits for the internet.
Run as admin and every 3rd attempt also restarts the whole adapter.

### 🔍 Tells you *why* it went down
Every outage gets a cause, worked out before Lifeline touches anything:
you switched Wi-Fi off, the network kicked you off, the signal faded, the router stopped
handing out addresses, or the router is fine and your provider is down.
And if Lifeline itself was cut off, it explains the gap when it starts again: a shutdown,
a Windows Update restart, a crash, or a battery that ran flat.

### ⬆️ Updates itself, if you want
Switch on **Update automatically** and Lifeline installs new versions by itself, so machines you can't
get to stay current. Off by default.

### 🫀 Lives in the tray
A heartbeat icon that changes colour, and animates while it's reviving.
Windows notifications tell you when the connection drops and when it's back.

### 📊 A real dashboard
Live latency, uptime, recoveries and downtime by hour, drawn with
[Bklit UI](https://bklit.com) charts, in an Apple-style dark glass design.
It opens as a compact native window on Windows, and as a web page served by
the daemon on Linux.

</td>
</tr>
</table>

## The tray icon

<p align="center"><img src="assets/tray-states.png" alt="Tray icon states" width="680"></p>

| | State | What it means |
|---|---|---|
| 🟢 | **Online** | Every check is passing. |
| 🟡 | **Limited** | Connected, but DNS is broken, the network wants a sign-in, or Tailscale on this machine is down. |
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

Lifeline always makes sure the radio ends up **on**, even if a step fails, including when
someone switched it off on purpose.

**Finding the cause:** when an outage is confirmed, Lifeline first collects evidence:
- the radio state and airplane mode
- the reason Windows or NetworkManager gave for the disconnect, and the signal strength on the last good check
- whether the adapter has an address
- whether the router answers (only used if it answered while things were working)
- whether the PC just woke from sleep

The cause and its evidence show up in **Activity → Outages** (tap one) and in the notification.

**After a gap:** Lifeline writes a small heartbeat (time, battery level, boot time) every few seconds.
If it starts and the last heartbeat wasn't a clean quit, it checks the Windows System event log
(Linux: the journal) and the last battery reading. It then reports whether the PC was shut down,
restarted for updates, crashed or lost power, or ran out of battery.

**With a VPN on:** if the internet drops while Wi-Fi is still connected and a VPN tunnel is up,
the VPN is usually just reconnecting (or its kill switch is blocking traffic until it does).
Lifeline shows *Waiting for ProtonVPN* and leaves Wi-Fi alone for `vpn_grace_secs` (60 s).
If Wi-Fi itself drops, or the VPN still hasn't recovered after that, it revives Wi-Fi as usual,
and after each attempt gives the VPN the same grace period to rebuild its tunnel before trying again.

**When Wi-Fi is fine but Tailscale isn't:** every check that finds the internet working also asks the Tailscale
client on this machine (`tailscale status`). If that says it isn't connected, Lifeline gives it time to sort itself
out, then reports the problem in the dashboard, the tray, the log and a notification:

| It says | What happened | What Lifeline does |
|---|---|---|
| **Service stopped** | Tailscale's service isn't running | Starts it after 90 s |
| **Not responding** | The service runs but is frozen | Restarts it after 3 min (admin / root) |
| **Not connected** | The client can't get through to Tailscale's servers | Restarts it after 5 min (admin / root), unless those servers are down or another device is connected through it |
| **App not running** | Windows: Tailscale goes idle without its tray app, unless *Run unattended* is on | Tells you |
| **Login expired**, **Needs approval** | Someone has to sign in, or approve the device | Tells you |
| **Turned off**, **Signed out**, **Disabled**, **Other user** | Somebody chose that | Shows it, no alarm |

If a fix doesn't help, it tries again after 5, 10, 20 and 40 minutes, then hourly. Set `fix_tailscale = false` to only be told.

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

### Windows

1. Download **`Lifeline.exe`** from the [latest release](https://github.com/Ravin06/Lifeline/releases/latest).
   It's a single file, with no installer.
2. Run it. The dashboard opens and a heartbeat appears in the tray.
3. Under **Settings**, turn on **Start with Windows**. From then on Lifeline starts silently in the tray (`--tray`) each time you sign in.

> [!TIP]
> If you want the adapter-restart escalation, start Lifeline as administrator.
> For example, create a Task Scheduler task with *Run with highest privileges*
> that runs `Lifeline.exe --tray` at log on.

To update, quit Lifeline from the tray and run the new `Lifeline.exe`, or switch on **Update automatically** under **Settings**.

Requires Windows 10 or 11 with the WebView2 runtime. Windows 11 includes it, and
most Windows 10 PCs already have it.

### Linux · NVIDIA DGX Spark

On Linux, Lifeline runs as a **systemd service** with no tray needed, so it suits headless
boxes. It controls Wi-Fi through **NetworkManager** (`nmcli`), which DGX OS, Ubuntu and most
desktop distros use. Pick `arm64` for the DGX Spark (Grace CPU), Jetson or a Raspberry Pi 4/5,
and `x86_64` for everything else.

```bash
# On the Spark (arm64). Use lifeline-linux-x86_64 on Intel/AMD machines.
curl -LO https://github.com/Ravin06/Lifeline/releases/latest/download/lifeline-linux-arm64.tar.gz
tar xzf lifeline-linux-arm64.tar.gz && cd lifeline-linux-arm64
sudo ./install.sh
```

That installs `/usr/local/bin/lifeline`, starts the `lifeline` service and enables it at boot.
Run the same commands again to update, or switch on **Update automatically** in the dashboard's **Settings**.

```console
$ lifeline status
● Lifeline · Online · 6 ms
  Every check passing
  Wi-Fi       HomeNetwork-5G (wlP9s9)
  Tailscale   connected
  Uptime      99.71% · 3 recoveries
  Dashboard   http://127.0.0.1:7878

  Recent activity:
  03:12:44  Back online after 4m 31s (8 revive attempts).
  03:08:13  Connection lost (internet unreachable). Starting Wi-Fi revival.
```

**The dashboard** listens on `127.0.0.1:7878`, so only that machine can reach it. Open it from your laptop with either:

```bash
ssh -L 7878:127.0.0.1:7878 spark      # then open http://localhost:7878
sudo tailscale serve --bg 7878        # run on the Spark: HTTPS on your tailnet only
```

| Command | |
|---|---|
| `lifeline status` | Status, Wi-Fi, Tailscale and recent activity |
| `lifeline diagnose` | Read-only self-test (never touches Wi-Fi) |
| `journalctl -u lifeline -f` | Live log |
| `sudo ./uninstall.sh [--purge]` | Remove the service (`--purge` also deletes settings and logs) |

> [!NOTE]
> Lifeline revives **Wi-Fi**. On a wired-only connection it still monitors and logs
> outages, but there's no Wi-Fi to switch off and on.

## Configuration

You can change everything from the **Settings** tab. The same values live in
`config.toml`, which reloads automatically when it changes:
`%LOCALAPPDATA%\Lifeline\` on Windows, `/var/lib/lifeline/` for the Linux service.

| Setting | Default | What it does |
|---|---|---|
| `check_interval_secs` | `15` | How often to check while online |
| `retry_interval_secs` | `30` | How often to revive Wi-Fi while offline |
| `failures_before_recovery` | `2` | Failed checks in a row before acting |
| `settle_secs` | `20` | How long to wait for Wi-Fi to come back after a revive |
| `probe_timeout_ms` | `3000` | Timeout for each probe |
| `tcp_targets` | Cloudflare, Google, Quad9 `:443` | Any one answering counts as online |
| `check_tailscale` | `true` | Also check Tailscale: its servers, and the client on this machine |
| `fix_tailscale` | `true` | Start Tailscale's service if it stopped, restart it if it's stuck (restarting needs admin or root) |
| `adapter_reset_every` | `3` | Every Nth attempt restarts the adapter (admin only, `0` = never) |
| `vpn_grace_secs` | `60` | With a VPN on, how long to let it reconnect before touching Wi-Fi (`0` = off) |
| `auto_update` | `false` | Install new versions of Lifeline from GitHub by itself |
| `notifications` | `true` | Notifications for drops and recoveries (Windows toasts; journal / `notify-send` on Linux) |
| `dashboard_addr` | `127.0.0.1:7878` | Linux: where the web dashboard listens |

The data folder also holds `lifeline.log`. `Lifeline.exe --diagnose` (Windows) and
`lifeline diagnose` (Linux) run a read-only self-test that never touches your Wi-Fi.

## FAQ

<details>
<summary><b>Will it fight me if I turn Wi-Fi off on purpose?</b></summary>
<br>
While it's online, Lifeline never touches Wi-Fi. It only acts once the internet has been
unreachable for two checks in a row. If you want Wi-Fi off for a while, click
<b>Pause</b> in the tray menu or the dashboard.
</details>

<details>
<summary><b>How does it know why the connection went down?</b></summary>
<br>
At the moment of the drop it checks:
- the Wi-Fi radio and airplane mode
- the disconnect reason Windows or NetworkManager reported
- the signal strength just before the drop
- whether the adapter has an address
- whether the router still answers
- whether the PC had just woken from sleep

A drop with good signal and a reason from the access point means the network kicked you off.
A router that answers while the internet doesn't points to your provider.
If the PC itself went down, the next start reads the event log and the last battery level it saw.
That tells a normal shutdown or update restart apart from a crash, a power cut or a flat battery.
Everything stays on your machine.
</details>

<details>
<summary><b>The machine is on Wi-Fi, but Tailscale shows it as offline. Why?</b></summary>
<br>
Then the problem is Tailscale on that machine, not its connection. Lifeline's dashboard says which one:
the service stopped or froze, the login expired (by default after 180 days), someone chose Disconnect, or on Windows
the Tailscale app isn't running. For a PC nobody sits at, turn on <b>Run unattended</b> in Tailscale's preferences
and turn off key expiry for it in Tailscale's admin console. On Windows, starting a stopped service works
without admin rights, but restarting a stuck one only works if Lifeline runs as administrator.
</details>

<details>
<summary><b>Will it turn Tailscale back on if I turn it off?</b></summary>
<br>
Not if you use Disconnect, sign out, run <code>tailscale down</code>, or disable its service: Lifeline
leaves those alone. If you only stop the service, Lifeline starts it again. Pause Lifeline
or set <code>fix_tailscale = false</code> to prevent that.
</details>

<details>
<summary><b>Does it work with ProtonVPN or another VPN?</b></summary>
<br>
Yes. Lifeline spots an active VPN tunnel (ProtonVPN, WireGuard, OpenVPN, Mullvad, NordVPN,
Cloudflare WARP, AnyConnect, GlobalProtect and others; Tailscale doesn't count). When the
internet drops but Wi-Fi is still connected, it gives the VPN time to reconnect
instead of switching Wi-Fi off in the middle of the VPN's own reconnect, which is what
makes VPN clients fail with connection errors. VPN blips that fix themselves don't trigger notifications.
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
<summary><b>How do automatic updates work?</b></summary>
<br>
They're off until you switch on <b>Update automatically</b>. Then Lifeline asks GitHub for the latest release every
6 hours, but only while the connection is healthy and Lifeline isn't paused. If there's a newer version, it downloads
it over HTTPS, compares it with the release's <code>SHA256SUMS.txt</code>, and starts it once to make sure it runs on this machine.
Only then does it replace itself and restart, which takes a few seconds. If anything goes wrong before that, the old version keeps
running and the reason is in the log.
<br><br>
On Windows it replaces <code>Lifeline.exe</code> where it is, so that folder has to be writable. On Linux it runs the new release's
<code>install.sh</code>, so it only works for the service that script set up. Your settings are kept.
<br><br>
The checksum catches broken downloads. It can't protect you if someone takes over this GitHub repository, so leave updates off
if you'd rather look at each release first.
</details>

<details>
<summary><b>Is the Linux dashboard safe to expose?</b></summary>
<br>
By default it only listens on <code>127.0.0.1</code>. It answers only requests addressed to
<code>localhost</code>, which blocks DNS-rebinding attacks, and commands need a custom header that
web pages on other sites can't send. To reach it remotely, prefer <code>tailscale serve</code> or an
SSH tunnel over binding it to <code>0.0.0.0</code>: the dashboard has no login.
</details>

<details>
<summary><b>How heavy is it?</b></summary>
<br>
It's a native Rust process that idles between checks. On Windows, the dashboard window
only exists while it's open. On Linux, the binary is a single ~1.6 MB file that needs only glibc, NetworkManager
and iproute2.
</details>

## Building from source

```powershell
# 1. The UI (React + Bklit charts) is bundled into one HTML file
cd ui
pnpm install
pnpm build
cd ..

# 2. Lifeline itself (the UI is compiled into the binary)
cargo build --release
# -> target/release/lifeline.exe  on Windows
# -> target/release/lifeline      on Linux
```

To cross-compile for the DGX Spark from an x86_64 Linux machine, install `gcc-aarch64-linux-gnu`, then run
`CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc cargo build --release --target aarch64-unknown-linux-gnu`.

On the MSVC toolchain, WebView2 is linked statically, so the result is one self-contained `.exe`.
You can cross-compile from Linux/WSL with `--target x86_64-pc-windows-gnu` (mingw-w64), but that build
needs `WebView2Loader.dll` next to the exe.

<details>
<summary><b>Project layout</b></summary>

```
src/
  main.rs         picks the platform
  watchdog.rs     the state machine: check → suspect → revive → retry   (shared)
  probe.rs        parallel TCP / DNS / HTTP / Tailscale probes          (shared)
  tailscale.rs    is Tailscale on this machine working?                 (shared)
  config.rs       config.toml                                           (shared)
  update.rs       finds, downloads and checks new versions of Lifeline   (shared)
  run.rs          runs other programs with a time limit                 (shared)
  art.rs          procedural icon art (also used by build.rs for the .exe icon)
  win/
    app.rs        tray icon, menu, event loop
    window.rs     the WebView2 app window + IPC
    wifi.rs       Wi-Fi radio toggle (WinRT), WLAN API, adapter restart
    sys.rs        autostart, notifications, single instance, network events
    tailscale.rs  Tailscale's service and app
    update.rs     swaps Lifeline.exe for the new one
  linux/
    daemon.rs     `lifeline run | status | diagnose`
    server.rs     the web dashboard (std-only HTTP)
    wifi.rs       nmcli radio toggle / reconnect, ip link restart
    sys.rs        lock file, root check, ip monitor events
    tailscale.rs  the tailscaled systemd service
    update.rs     runs the new release's install.sh
packaging/linux/  systemd unit, install.sh, uninstall.sh
ui/               React + Tailwind + Bklit charts → dist/index.html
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
