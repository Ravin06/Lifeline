// Bridge between the Rust app and this UI. Three transports:
//
//  * Windows app window: Rust pushes state with `window.__lifelineUpdate(state)`
//    (seeded via `window.__LIFELINE_STATE__`), and the UI sends commands with
//    `window.ipc.postMessage(JSON)`.
//  * Linux web dashboard: the server inlines `__LIFELINE_HTTP__` and the state.
//    The UI polls `api/state` and POSTs commands to `api/cmd`.
//  * Anything else (e.g. `pnpm dev`): a demo with simulated data.

import { useEffect, useState } from "react"

export type Mood = "starting" | "online" | "limited" | "offline" | "reviving" | "paused"

export interface Sample {
  t: number // unix ms
  ms: number | null // null = failed check
}
export type CauseKind = "user" | "wake" | "wifi" | "router" | "upstream" | "dns" | "vpn" | "host" | "unknown"
export interface Cause {
  kind: CauseKind
  /** One short line, e.g. "Wi-Fi was switched off on this PC". */
  title: string
  /** The facts behind it. */
  evidence: string[]
}
export interface Outage {
  start: number
  end: number | null
  attempts: number
  cause?: Cause | null
}
/** What happened while Lifeline wasn't running (shutdown, crash, flat battery…). */
export interface Gap extends Cause {
  from: number
  to: number
  level: "info" | "warn" | "bad"
}
export interface LogEvent {
  t: number
  level: "ok" | "warn" | "bad" | "info"
  text: string
}
export interface Settings {
  check_interval_secs: number
  retry_interval_secs: number
  failures_before_recovery: number
  settle_secs: number
  adapter_reset_every: number
  vpn_grace_secs: number
  check_tailscale: boolean
  fix_tailscale: boolean
  auto_update: boolean
  notifications: boolean
}
export interface State {
  version: string
  mood: Mood
  headline: string
  detail: string
  latencyMs: number | null
  /** Tailscale on this machine; null when it isn't checked. */
  tailscale: {
    /** "off" = the user's choice (turned off, signed out), not a fault. */
    level: "ok" | "warn" | "bad" | "off"
    label: string
    detail: string
  } | null
  wifi: {
    ssid: string | null
    adapter: string
    alias: string
    connected: boolean
  } | null
  uptimePct: number
  recoveries: number
  attempts: number
  outageSecs: number | null
  nextRetrySecs: number | null
  startedAt: number
  lastCheck: number | null
  samples: Sample[]
  outages: Outage[]
  events: LogEvent[]
  settings: Settings
  autostart: boolean
  admin: boolean
  platform?: "windows" | "linux"
  host?: string
  dataDir?: string
  /** Name of the active VPN, if any. */
  vpn?: string | null
  /** Seconds left while Lifeline waits for the VPN to reconnect. */
  vpnWaitSecs?: number | null
  lastSession?: Gap | null
  /** How keeping Lifeline up to date is going, when that's switched on. */
  updateNote?: string | null
}

export type Command =
  | { cmd: "ready" }
  | { cmd: "check" }
  | { cmd: "revive" }
  | { cmd: "pause"; value: boolean }
  | { cmd: "autostart"; value: boolean }
  | { cmd: "openLog" }
  | { cmd: "openSettingsFile" }
  | { cmd: "saveSettings"; value: Settings }

declare global {
  interface Window {
    ipc?: { postMessage: (msg: string) => void }
    __LIFELINE_STATE__?: State
    __lifelineUpdate?: (s: State) => void
    __LIFELINE_HTTP__?: boolean
  }
}

const isHttp = typeof window !== "undefined" && !!window.__LIFELINE_HTTP__
export const isDemo = typeof window !== "undefined" && !window.ipc && !isHttp

async function poll() {
  try {
    const r = await fetch("api/state", { cache: "no-store" })
    if (!r.ok) return
    const s: State | null = await r.json()
    // The daemon updated itself: load the page that belongs to it.
    const loaded = window.__LIFELINE_STATE__?.version
    if (s && loaded && s.version !== loaded) location.reload()
    else if (s) window.__lifelineUpdate?.(s)
  } catch {
    /* daemon restarting: try again on the next tick */
  }
}

export function send(c: Command) {
  if (window.ipc) window.ipc.postMessage(JSON.stringify(c))
  else if (isHttp) {
    if (c.cmd === "ready") return
    fetch("api/cmd", {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Lifeline": "1" },
      body: JSON.stringify(c),
    }).then(() => setTimeout(poll, 400))
  } else demo.handle(c)
}

export function useLifeline(): State {
  const [state, setState] = useState<State>(() => window.__LIFELINE_STATE__ ?? demo.state())
  useEffect(() => {
    window.__lifelineUpdate = (s) => setState(s)
    if (isDemo) return demo.start(setState)
    if (isHttp) {
      const id = setInterval(poll, 2000)
      return () => clearInterval(id)
    }
    send({ cmd: "ready" })
    return () => {
      window.__lifelineUpdate = undefined
    }
  }, [])
  return state
}

// ---------------------------------------------------------------------------
// Demo mode: a plausible day with a couple of outages, plus live ticking.

const demo = (() => {
  const now = Date.now()
  const H = 3600_000
  const started = now - 26 * H
  let latency = 14
  const samples: Sample[] = []
  for (let i = 239; i >= 0; i--) {
    const t = now - i * 15_000
    latency = Math.max(4, Math.min(60, latency + (Math.random() - 0.5) * 6))
    const down = i > 150 && i < 162
    samples.push({
      t,
      ms: down ? null : Math.round(latency + (i % 37 === 0 ? 30 : 0)),
    })
  }
  const outages: Outage[] = [
    {
      start: now - 40 * 60_000,
      end: now - 37 * 60_000,
      attempts: 3,
      cause: {
        kind: "wifi",
        title: 'Dropped from "HomeNetwork-5G"',
        evidence: [
          "Reported at 14:02:11: The network disconnected this PC",
          "Signal was 78% on the last good check",
          "Signal was fine, so the network most likely kicked this PC off",
        ],
      },
    },
    {
      start: now - 5.2 * H,
      end: now - 4.8 * H,
      attempts: 41,
      cause: {
        kind: "upstream",
        title: "The internet behind the router went down",
        evidence: ["The router at 192.168.1.1 answers, so Wi-Fi is fine: the provider or the router's internet link is down"],
      },
    },
    {
      start: now - 11.5 * H,
      end: now - 11.45 * H,
      attempts: 0,
      cause: {
        kind: "user",
        title: "Wi-Fi was switched off on this PC",
        evidence: ["The Wi-Fi radio is off and Lifeline didn't do it: Quick Settings, a hotkey or another app"],
      },
    },
    {
      start: now - 19 * H,
      end: now - 18.7 * H,
      attempts: 33,
      cause: {
        kind: "wifi",
        title: 'Wi-Fi signal faded on "HomeNetwork-5G"',
        evidence: ["Signal was 18% on the last good check", "PC was on battery at 41%"],
      },
    },
  ]
  const ev = (minsAgo: number, level: LogEvent["level"], text: string): LogEvent => ({
    t: now - minsAgo * 60_000,
    level,
    text,
  })
  const events: LogEvent[] = [
    ev(37, "ok", "Back online after 3m 04s (3 revive attempts)."),
    ev(38, "bad", "Attempt 2: still offline. Next try in 30s."),
    ev(38.5, "info", 'Asked Windows to reconnect to "HomeNetwork-5G".'),
    ev(39, "info", "Attempt 1: switched Wi-Fi off and back on."),
    ev(40, "bad", "Connection lost (internet unreachable). Starting Wi-Fi revival."),
    ev(40.1, "warn", "Check failed (internet unreachable). Re-checking in a few seconds."),
    ev(288, "ok", "Back online after 24m 12s (41 revive attempts)."),
    ev(312, "bad", "Connection lost (internet unreachable). Starting Wi-Fi revival."),
    ev(26 * 60, "info", "Lifeline started. Checking every 15s."),
  ]
  let s: State = {
    version: "1.6.0",
    mood: "online",
    headline: "Online · 14 ms",
    detail: "Every check passing",
    latencyMs: 14,
    tailscale: { level: "ok", label: "Connected", detail: "Other devices can reach this one." },
    wifi: {
      ssid: "HomeNetwork-5G",
      adapter: "Intel(R) Wi-Fi 6E AX211 160MHz",
      alias: "Wi-Fi",
      connected: true,
    },
    uptimePct: 96.84,
    recoveries: 4,
    attempts: 0,
    outageSecs: null,
    nextRetrySecs: null,
    startedAt: started,
    lastCheck: now,
    samples,
    outages,
    events,
    settings: {
      check_interval_secs: 15,
      retry_interval_secs: 30,
      failures_before_recovery: 2,
      settle_secs: 20,
      adapter_reset_every: 3,
      vpn_grace_secs: 60,
      check_tailscale: true,
      fix_tailscale: true,
      auto_update: false,
      notifications: true,
    },
    autostart: true,
    admin: false,
    platform: new URLSearchParams(location.search).get("platform") === "linux" ? "linux" : "windows",
    host: new URLSearchParams(location.search).get("platform") === "linux" ? "spark-7c1e" : "DESKTOP-LIFELINE",
    dataDir: "/var/lib/lifeline",
    vpn: new URLSearchParams(location.search).has("vpn") ? "ProtonVPN" : null,
    vpnWaitSecs: null,
    lastSession: {
      from: now - 26.6 * H,
      to: started,
      level: "bad",
      kind: "host",
      title: "The battery most likely ran out",
      evidence: [
        "The OS didn't shut down cleanly and the battery was nearly empty",
        "Last heard from Lifeline " +
          new Date(now - 26.6 * H).toLocaleString([], {
            weekday: "short",
            hour: "2-digit",
            minute: "2-digit",
          }),
        "At that point the PC was on battery at 4%",
      ],
    },
  }
  // ?mood=offline etc. previews other states.
  const forced = new URLSearchParams(location.search).get("mood") as Mood | null
  if (forced === "offline" || forced === "reviving") {
    s = {
      ...s,
      mood: forced,
      headline: forced === "offline" ? "Offline 6m 12s · retry in 18s" : "Reviving Wi-Fi (attempt 13)…",
      detail: 'Dropped from "HomeNetwork-5G"',
      outages: [
        {
          start: now - 372_000,
          end: null,
          attempts: 13,
          cause: {
            kind: "wifi",
            title: 'Dropped from "HomeNetwork-5G"',
            evidence: [
              "Reported at 14:02:11: The network disconnected this PC",
              "Signal was 78% on the last good check",
              "Signal was fine, so the network most likely kicked this PC off",
            ],
          },
        },
        ...outages,
      ],
      latencyMs: null,
      tailscale: { level: "bad", label: "No internet", detail: "Tailscale can't connect until the internet is back." },
      attempts: 13,
      outageSecs: 372,
      nextRetrySecs: 18,
      samples: [...samples.slice(25), ...Array.from({ length: 25 }, (_, i) => ({ t: now + i, ms: null }))].map((x, i, a) => ({
        ...x,
        t: now - (a.length - 1 - i) * 15_000,
      })),
    }
  }

  // ?tailscale=down previews a Tailscale problem while the internet works.
  if (new URLSearchParams(location.search).get("tailscale") === "down") {
    const detail = "Open Tailscale on this PC and sign in again. For a PC you can't get to, turn off key expiry for it in Tailscale's admin console."
    s = {
      ...s,
      mood: "limited",
      headline: "Online, but Tailscale's login has expired",
      detail,
      tailscale: { level: "bad", label: "Login expired", detail },
      events: [ev(2, "bad", `Online, but Tailscale's login has expired. ${detail}`), ...events],
    }
  }

  return {
    state: () => s,
    start(set: (s: State) => void) {
      const id = setInterval(() => {
        if (s.mood !== "online") return
        latency = Math.max(4, Math.min(60, latency + (Math.random() - 0.5) * 6))
        const ms = Math.round(latency)
        s = {
          ...s,
          latencyMs: ms,
          headline: `Online · ${ms} ms`,
          lastCheck: Date.now(),
          samples: [...s.samples.slice(-239), { t: Date.now(), ms }],
          // keep the headline and the chart badge in step
        }
        set(s)
      }, 2000)
      return () => clearInterval(id)
    },
    handle(c: Command) {
      if (c.cmd === "pause")
        s = {
          ...s,
          mood: c.value ? "paused" : "online",
          headline: c.value ? "Paused" : "Online",
        }
      if (c.cmd === "autostart") s = { ...s, autostart: c.value }
      if (c.cmd === "saveSettings") s = { ...s, settings: c.value }
      window.__lifelineUpdate?.(s)
    },
  }
})()
