// The Lifeline app window: Apple-style layout and controls on smoked glass.

import { useState, type CSSProperties, type ReactNode } from "react"
import { Activity, Gauge as GaugeIcon, Pause, Play, RefreshCw, Settings as SettingsIcon, Zap } from "lucide-react"

import { isDemo, send, useLifeline, type State } from "@/lib/bridge"
import { cn } from "@/lib/utils"
import { Capsule, Dot, MOOD } from "./kit"
import { GlassOverview } from "./Overview"
import { GlassActivity } from "./Activity"
import { GlassSettings } from "./Settings"
import "./glass.css"

type Tab = "overview" | "activity" | "settings"
const TABS: { id: Tab; label: string; icon: ReactNode }[] = [
  { id: "overview", label: "Overview", icon: <GaugeIcon /> },
  { id: "activity", label: "Activity", icon: <Activity /> },
  { id: "settings", label: "Settings", icon: <SettingsIcon /> },
]

export default function GlassApp() {
  const s = useLifeline()
  const [tab, setTab] = useState<Tab>(() => (new URLSearchParams(location.search).get("tab") as Tab) || "overview")
  const m = MOOD[s.mood]

  return (
    <div
      className="glass-root dark relative flex h-svh overflow-hidden"
      style={{ "--mood": m.color, "--chart-line-primary": m.color } as CSSProperties}
    >
      <Rail s={s} tab={tab} setTab={setTab} />
      <main className="relative z-10 flex min-w-0 flex-1 flex-col overflow-y-auto">
        <Toolbar s={s} title={TABS.find((t) => t.id === tab)!.label} />
        <div key={tab} className="flex flex-col gap-4 px-5 pb-4">
          {tab === "overview" && <GlassOverview s={s} />}
          {tab === "activity" && <GlassActivity s={s} />}
          {tab === "settings" && <GlassSettings s={s} />}
        </div>
        <footer className="g-foot mt-auto pb-3 text-center text-[var(--g-label-3)]">
          Lifeline {s.version} · running since{" "}
          {new Date(s.startedAt).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" })}
          {isDemo && " · demo data"}
        </footer>
      </main>
    </div>
  )
}

function AppIcon() {
  return (
    <div
      className="grid size-10 place-items-center rounded-full transition-colors duration-700"
      style={{ background: "var(--mood)", boxShadow: "0 0 22px -4px var(--mood), inset 0 1px 0 rgba(255,255,255,.35)" }}
    >
      <svg width="20" height="20" viewBox="0 0 24 24">
        <path d="M2 13h5l2-6 4 11 2.5-7 1.5 2H22" fill="none" stroke="#0b0d10" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </div>
  )
}

/** Slim navigation rail: icon over label, the selected item on a soft tile. */
function Rail({ s, tab, setTab }: { s: State; tab: Tab; setTab: (t: Tab) => void }) {
  const m = MOOD[s.mood]
  return (
    <aside className="relative z-10 flex w-[84px] shrink-0 flex-col items-center gap-1 border-r border-white/[0.06] bg-black/20 py-4">
      <div title={`Lifeline · ${s.host ?? ""}`} className="mb-5">
        <AppIcon />
      </div>
      {TABS.map((t) => {
        const on = tab === t.id
        return (
          <button
            key={t.id}
            onClick={() => setTab(t.id)}
            className={cn(
              "g-press relative flex w-[66px] flex-col items-center gap-1 rounded-[16px] py-2.5 text-[11px] font-medium",
              on ? "bg-white/[0.08] text-white shadow-[inset_0_1px_0_rgba(255,255,255,.08)]" : "text-[var(--g-label-2)] hover:bg-white/[0.04]",
            )}
          >
            {on && <span className="absolute top-1/2 -left-[9px] h-6 w-[3px] -translate-y-1/2 rounded-full bg-[var(--g-green)]" />}
            <span className={cn("[&>svg]:size-[20px] [&>svg]:stroke-[2]", on && "text-[var(--g-green)]")}>{t.icon}</span>
            {t.label}
          </button>
        )
      })}
      <div className="mt-auto flex flex-col items-center gap-1.5" title={s.headline}>
        <Dot color={m.color} live={s.mood !== "paused" && s.mood !== "offline"} />
        <span className="text-[10.5px] font-semibold" style={{ color: m.color }}>
          {m.word}
        </span>
      </div>
    </aside>
  )
}

function Toolbar({ s, title }: { s: State; title: string }) {
  const paused = s.mood === "paused"
  return (
    <header className="sticky top-0 z-20 flex flex-wrap items-center gap-2 px-5 pt-4 pb-3">
      {/* scroll-edge effect: content blurs and fades under the toolbar */}
      <div className="pointer-events-none absolute inset-0 -z-10 backdrop-blur-xl [mask-image:linear-gradient(to_bottom,#000_55%,transparent)]" />
      <div className="mr-auto min-w-0">
        <h1 className="g-large-title g-display">{title}</h1>
        <div className="g-foot truncate">Network watchdog{s.host ? ` · ${s.host}` : ""}</div>
      </div>
      <Capsule icon={<RefreshCw />} onClick={() => send({ cmd: "check" })}>
        Check now
      </Capsule>
      <Capsule icon={<Zap />} onClick={() => send({ cmd: "revive" })}>
        Revive Wi-Fi
      </Capsule>
      <Capsule primary icon={paused ? <Play /> : <Pause />} onClick={() => send({ cmd: "pause", value: !paused })}>
        {paused ? "Resume" : "Pause"}
      </Capsule>
    </header>
  )
}
