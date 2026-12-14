import { useMemo, useState, type CSSProperties, type ReactNode } from "react"
import { curveMonotoneX } from "d3-shape"
import {
  Activity,
  FileText,
  Gauge as GaugeIcon,
  Pause,
  Play,
  RefreshCw,
  Settings as SettingsIcon,
  ShieldCheck,
  Lock,
  Wifi,
  WifiOff,
  Zap,
} from "lucide-react"

import { LiveLineChart } from "@/components/charts/live-line-chart"
import { LiveLine } from "@/components/charts/live-line"
import { LiveXAxis } from "@/components/charts/live-x-axis"
import { LiveYAxis } from "@/components/charts/live-y-axis"
import { Gauge } from "@/components/charts/gauge"
import { BarChart } from "@/components/charts/bar-chart"
import { Bar } from "@/components/charts/bar"
import { BarXAxis } from "@/components/charts/bar-x-axis"
import { Grid } from "@/components/charts/grid"
import { ChartTooltip } from "@/components/charts/tooltip"
import { AreaSparkline, BarSparkline } from "@/components/charts/sparkline"
import { Button } from "@/components/ui/button"
import { cn } from "@/lib/utils"
import { isDemo, send, useLifeline, type Mood, type Settings, type State } from "@/lib/bridge"

const MOOD: Record<Mood, { color: string; word: string }> = {
  online: { color: "#10B981", word: "Alive" },
  limited: { color: "#F59E0B", word: "Limited" },
  offline: { color: "#EF4444", word: "Down" },
  reviving: { color: "#8B5CF6", word: "Reviving" },
  paused: { color: "#64748B", word: "Paused" },
  starting: { color: "#3B82F6", word: "Starting" },
}

type Tab = "overview" | "activity" | "settings"

function fmtDur(secs: number) {
  const s = Math.max(0, Math.round(secs))
  if (s < 60) return `${s}s`
  if (s < 3600) return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`
  return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`
}
const time = (t: number) => new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" })

export default function App() {
  const s = useLifeline()
  const [tab, setTab] = useState<Tab>(() => (new URLSearchParams(location.search).get("tab") as Tab) || "overview")
  const mood = MOOD[s.mood]

  return (
    <div
      className="relative min-h-svh overflow-hidden bg-[#090C12] text-foreground"
      style={{ "--mood": mood.color, "--chart-line-primary": mood.color } as CSSProperties}
    >
      {/* ambient glow in the mood colour */}
      <div
        className="pointer-events-none absolute -top-48 -left-32 size-[640px] rounded-full opacity-25 blur-3xl transition-colors duration-700"
        style={{ background: "radial-gradient(circle, var(--mood), transparent 65%)" }}
      />
      <div className="relative mx-auto flex max-w-[1180px] flex-col gap-5 px-6 py-5">
        <Header s={s} tab={tab} setTab={setTab} />
        {tab === "overview" && <Overview s={s} />}
        {tab === "activity" && <ActivityTab s={s} />}
        {tab === "settings" && <SettingsTab s={s} />}
        <footer className="pt-1 pb-2 text-center text-xs text-muted-foreground/70">
          Lifeline v{s.version} · running since {new Date(s.startedAt).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" })}
          {isDemo && " · demo data"}
        </footer>
      </div>
    </div>
  )
}

// ---------------------------------------------------------------------------

function Logo() {
  return (
    <div className="grid size-9 place-items-center rounded-full bg-[var(--mood)] shadow-[0_0_28px_var(--mood)] transition-colors duration-700">
      <svg width="20" height="20" viewBox="0 0 24 24">
        <path d="M2 13h5l2-6 4 11 2.5-7 1.5 2H22" fill="none" stroke="#fff" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </div>
  )
}

function Header({ s, tab, setTab }: { s: State; tab: Tab; setTab: (t: Tab) => void }) {
  const paused = s.mood === "paused"
  const tabs: { id: Tab; label: string; icon: ReactNode }[] = [
    { id: "overview", label: "Overview", icon: <GaugeIcon className="size-4" /> },
    { id: "activity", label: "Activity", icon: <Activity className="size-4" /> },
    { id: "settings", label: "Settings", icon: <SettingsIcon className="size-4" /> },
  ]
  return (
    <header className="flex flex-wrap items-center gap-4">
      <Logo />
      <div className="mr-2">
        <div className="text-[17px] font-semibold tracking-tight">Lifeline</div>
        <div className="text-xs text-muted-foreground">Network watchdog{s.host ? ` · ${s.host}` : ""}</div>
      </div>
      <nav className="flex rounded-full border border-white/10 bg-white/[0.03] p-1">
        {tabs.map((t) => (
          <button
            key={t.id}
            onClick={() => setTab(t.id)}
            className={cn(
              "flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-sm text-muted-foreground transition-colors hover:text-foreground",
              tab === t.id && "bg-white/10 text-foreground",
            )}
          >
            {t.icon}
            {t.label}
          </button>
        ))}
      </nav>
      <div className="ml-auto flex gap-2">
        <Button variant="outline" size="sm" onClick={() => send({ cmd: "check" })}>
          <RefreshCw /> Check now
        </Button>
        <Button variant="outline" size="sm" onClick={() => send({ cmd: "revive" })}>
          <Zap /> Revive Wi-Fi
        </Button>
        <Button size="sm" variant={paused ? "default" : "secondary"} onClick={() => send({ cmd: "pause", value: !paused })}>
          {paused ? <Play /> : <Pause />} {paused ? "Resume" : "Pause"}
        </Button>
      </div>
    </header>
  )
}

function Card({
  title,
  icon,
  action,
  children,
  className,
}: {
  title?: string
  icon?: ReactNode
  action?: ReactNode
  children: ReactNode
  className?: string
}) {
  return (
    <section className={cn("rounded-2xl border border-white/[0.07] bg-[#10151F]/80 p-5 backdrop-blur", className)}>
      {title && (
        <div className="mb-3 flex items-center">
          <h3 className="flex items-center gap-2 text-[11px] font-semibold tracking-[0.14em] text-muted-foreground uppercase">
            {icon}
            {title}
          </h3>
          {action && <div className="-my-2 ml-auto">{action}</div>}
        </div>
      )}
      {children}
    </section>
  )
}

// ---------------------------------------------------------------------------

function Overview({ s }: { s: State }) {
  const mood = MOOD[s.mood]
  const ok = s.samples.filter((x) => x.ms !== null).map((x) => x.ms as number)
  const avg = ok.length ? Math.round(ok.reduce((a, b) => a + b, 0) / ok.length) : null
  const p95 = ok.length ? [...ok].sort((a, b) => a - b)[Math.floor(ok.length * 0.95) - 1] ?? ok[0] : null

  const live = useMemo(
    () => s.samples.slice(-80).map((x) => ({ time: x.t / 1000, value: x.ms ?? 0 })),
    [s.samples],
  )
  const spark = useMemo(() => s.samples.slice(-60).map((x, i) => ({ i, value: x.ms ?? 0 })), [s.samples])

  return (
    <>
      {/* Hero: status + live latency */}
      <Card className="grid gap-4 p-0 md:grid-cols-[300px_1fr]">
        <div className="flex flex-col justify-between gap-6 p-6">
          <div>
            <div className="flex items-center gap-2.5 text-xs font-bold tracking-[0.18em] uppercase" style={{ color: mood.color }}>
              <span className="relative flex size-2.5">
                {s.mood !== "paused" && s.mood !== "offline" && (
                  <span className="absolute inline-flex size-full animate-ping rounded-full bg-[var(--mood)] opacity-70" />
                )}
                <span className="relative inline-flex size-2.5 rounded-full bg-[var(--mood)]" />
              </span>
              {mood.word}
            </div>
            <div className="mt-3 text-[28px] leading-tight font-semibold tracking-tight">{s.headline}</div>
            <div className="mt-1 text-sm text-muted-foreground">{s.detail}</div>
          </div>
          <div className="space-y-2 text-sm">
            <Row icon={s.wifi?.connected ? <Wifi className="size-4" /> : <WifiOff className="size-4" />} label="Wi-Fi">
              {s.wifi ? (s.wifi.connected ? s.wifi.ssid ?? "Connected" : "Not connected") : "No adapter"}
            </Row>
            {s.vpn && (
              <Row icon={<Lock className="size-4" />} label="VPN">
                {s.vpn}
                {s.vpnWaitSecs != null && <span className="text-amber-400"> · reconnecting</span>}
              </Row>
            )}
            <Row icon={<ShieldCheck className="size-4" />} label="Tailscale">
              <span className={s.tailscaleOk ? "text-emerald-400" : s.tailscaleOk === false ? "text-red-400" : ""}>
                {s.tailscaleOk ? "Reachable" : s.tailscaleOk === false ? "Unreachable" : "—"}
              </span>
            </Row>
            <Row icon={<RefreshCw className="size-4" />} label="Last check">
              {s.lastCheck ? time(s.lastCheck) : "—"}
            </Row>
          </div>
        </div>
        <div className="min-h-[260px] border-l border-white/[0.06] p-4 pl-2">
          <div className="mb-1 flex items-baseline justify-between px-3">
            <span className="text-[11px] font-semibold tracking-[0.14em] text-muted-foreground uppercase">Live latency</span>
            <span className="text-xs text-muted-foreground">last 15 min</span>
          </div>
          <div className="h-[230px]">
            <LiveLineChart
              data={live}
              value={s.latencyMs ?? 0}
              window={900}
              margin={{ right: 64, left: 36, top: 16, bottom: 28 }}
              style={{ height: 230 }}
              paused={s.mood === "paused"}
            >
              <LiveLine dataKey="value" curve={curveMonotoneX} formatValue={(v) => `${Math.round(v)} ms`} />
              <LiveXAxis />
              <LiveYAxis allowDecimals={false} formatValue={(v) => `${Math.round(v)}`} />
            </LiveLineChart>
          </div>
        </div>
      </Card>

      {/* Stat cards */}
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Card title="Uptime" className="flex flex-col">
          <div className="-mt-1 flex flex-1 items-center justify-center">
            <Gauge
              value={s.uptimePct}
              centerValue={s.uptimePct / 100}
              defaultLabel="since start"
              totalNotches={36}
              formatOptions={{ style: "percent", maximumFractionDigits: 2 }}
              height={150}
              activeFill="var(--mood)"
              inactiveFill="rgba(255,255,255,0.09)"
            />
          </div>
        </Card>
        <Card title="Latency">
          <Big value={avg} unit="ms" label="average" />
          <div className="mt-2 flex gap-4 text-xs text-muted-foreground">
            <span>
              now <b className="text-foreground">{s.latencyMs ?? "—"}</b>
            </span>
            <span>
              p95 <b className="text-foreground">{p95 ?? "—"}</b>
            </span>
          </div>
          <div className="mt-3">
            <AreaSparkline data={spark} dataKey="value" height={46} animate={false} />
          </div>
        </Card>
        <Card title="Recoveries">
          <Big value={s.recoveries} label="outages fixed automatically" />
          <div className="mt-3">
            <BarSparkline data={outageBars(s)} dataKey="value" height={58} color="#8B5CF6" animate={false} />
          </div>
          <div className="mt-1 text-[11px] text-muted-foreground">revive attempts per outage</div>
        </Card>
        <Card title="Right now">
          {s.mood === "offline" || s.mood === "reviving" ? (
            <>
              <Big value={s.attempts} label="revive attempts so far" />
              <div className="mt-3 space-y-1.5 text-sm">
                <Row label="Down for">{s.outageSecs != null ? fmtDur(s.outageSecs) : "—"}</Row>
                <Row label="Next try">{s.nextRetrySecs != null ? `in ${s.nextRetrySecs}s` : "now"}</Row>
              </div>
            </>
          ) : (
            <>
              <Big value={s.outages.length} label="outages since start" />
              <div className="mt-3 space-y-1.5 text-sm">
                <Row label="Longest">{longest(s)}</Row>
                <Row label="Last">{s.outages[0] ? ago(s.outages[0].start) : "never"}</Row>
              </div>
            </>
          )}
        </Card>
      </div>

      {/* Downtime per hour */}
      <Card title="Downtime by hour · last 24 h" icon={<Activity className="size-3.5" />}>
        <div>
          <BarChart data={downtimeByHour(s)} xDataKey="hour" aspectRatio="5.5 / 1">
            <Grid horizontal />
            <Bar dataKey="minutes" fill="#EF4444" lineCap="round" />
            <BarXAxis />
            <ChartTooltip />
          </BarChart>
        </div>
      </Card>
    </>
  )
}

function Row({ icon, label, children }: { icon?: ReactNode; label: string; children: ReactNode }) {
  return (
    <div className="flex items-center gap-2 text-muted-foreground">
      {icon}
      <span>{label}</span>
      <span className="ml-auto truncate text-foreground">{children}</span>
    </div>
  )
}

function Big({ value, unit, label }: { value: number | null; unit?: string; label: string }) {
  return (
    <div>
      <div className="text-[32px] leading-none font-semibold tracking-tight tabular-nums">
        {value ?? "—"}
        {unit && value != null && <span className="ml-1 text-sm font-normal text-muted-foreground">{unit}</span>}
      </div>
      <div className="mt-1.5 text-xs text-muted-foreground">{label}</div>
    </div>
  )
}

function outageBars(s: State) {
  const rows = [...s.outages].reverse().slice(-16).map((o, i) => ({ i, value: Math.max(1, o.attempts) }))
  return rows.length ? rows : [{ i: 0, value: 0 }]
}

function longest(s: State) {
  let best = 0
  for (const o of s.outages) best = Math.max(best, ((o.end ?? Date.now()) - o.start) / 1000)
  return best ? fmtDur(best) : "—"
}

function ago(t: number) {
  return `${fmtDur((Date.now() - t) / 1000)} ago`
}

function downtimeByHour(s: State) {
  const H = 3600_000
  const end = Math.ceil(Date.now() / H) * H
  const rows = Array.from({ length: 24 }, (_, i) => {
    const from = end - (24 - i) * H
    const to = from + H
    let ms = 0
    for (const o of s.outages) {
      const a = Math.max(from, o.start)
      const b = Math.min(to, o.end ?? Date.now())
      if (b > a) ms += b - a
    }
    return { hour: new Date(from).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }), minutes: Math.round((ms / 60_000) * 10) / 10 }
  })
  return rows
}

// ---------------------------------------------------------------------------

const LEVEL: Record<string, string> = {
  ok: "border-emerald-500",
  warn: "border-amber-500",
  bad: "border-red-500",
  info: "border-sky-500",
}

function ActivityTab({ s }: { s: State }) {
  return (
    <div className="grid gap-4 lg:grid-cols-[1fr_1.4fr]">
      <Card title="Outages">
        <table className="w-full text-sm">
          <thead>
            <tr className="text-left text-xs text-muted-foreground">
              <th className="pb-2 font-normal">Started</th>
              <th className="pb-2 text-right font-normal">Lasted</th>
              <th className="pb-2 text-right font-normal">Attempts</th>
            </tr>
          </thead>
          <tbody>
            {s.outages.length === 0 && (
              <tr>
                <td colSpan={3} className="py-6 text-center text-muted-foreground">
                  No outages since Lifeline started ✨
                </td>
              </tr>
            )}
            {s.outages.map((o) => (
              <tr key={o.start} className="border-t border-white/[0.06]">
                <td className="py-2.5">
                  {new Date(o.start).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" })}
                </td>
                <td className="py-2.5 text-right tabular-nums">
                  {o.end ? fmtDur((o.end - o.start) / 1000) : <span className="text-red-400">ongoing</span>}
                </td>
                <td className="py-2.5 text-right tabular-nums">{o.attempts}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </Card>
      <Card
        title="Activity log"
        action={
          s.platform === "linux" ? (
            <code className="text-xs text-muted-foreground">journalctl -u lifeline -f</code>
          ) : (
            <Button variant="ghost" size="sm" onClick={() => send({ cmd: "openLog" })}>
              <FileText /> Open full log
            </Button>
          )
        }
      >
        <ul className="max-h-[540px] space-y-0 overflow-auto pr-1 text-[13.5px]">
          {s.events.map((e, i) => (
            <li key={i} className={cn("grid grid-cols-[92px_1fr] gap-3 border-l-2 py-2 pl-3", LEVEL[e.level])}>
              <time className="whitespace-nowrap text-muted-foreground tabular-nums">{time(e.t)}</time>
              <span>{e.text}</span>
            </li>
          ))}
        </ul>
      </Card>
    </div>
  )
}

// ---------------------------------------------------------------------------

function SettingsTab({ s }: { s: State }) {
  const [v, setV] = useState<Settings>(s.settings)
  const [saved, setSaved] = useState(false)
  const set = <K extends keyof Settings>(k: K, val: Settings[K]) => {
    setV({ ...v, [k]: val })
    setSaved(false)
  }
  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <Card title="Watchdog">
        <div className="space-y-5">
          <Num label="Check every" hint="How often to check while online" unit="s" value={v.check_interval_secs} min={5} max={300} onChange={(x) => set("check_interval_secs", x)} />
          <Num label="Retry every" hint="Wi-Fi revive interval while offline" unit="s" value={v.retry_interval_secs} min={10} max={600} onChange={(x) => set("retry_interval_secs", x)} />
          <Num label="Failures before acting" hint="Failed checks in a row before reviving" value={v.failures_before_recovery} min={1} max={10} onChange={(x) => set("failures_before_recovery", x)} />
          <Num label="Wait after revive" hint="How long to wait for Wi-Fi to come back" unit="s" value={v.settle_secs} min={5} max={120} onChange={(x) => set("settle_secs", x)} />
          <Num
            label="Restart adapter every"
            hint={
              s.admin
                ? "Every Nth attempt restarts the adapter (0 = never)"
                : `Needs Lifeline to run as ${s.platform === "linux" ? "root" : "administrator"} (0 = never)`
            }
            unit="tries"
            value={v.adapter_reset_every}
            min={0}
            max={20}
            onChange={(x) => set("adapter_reset_every", x)}
          />
          <Num
            label="VPN grace period"
            hint="With a VPN on (ProtonVPN, WireGuard…), give it this long to reconnect before touching Wi-Fi (0 = off)"
            unit="s"
            value={v.vpn_grace_secs}
            min={0}
            max={600}
            onChange={(x) => set("vpn_grace_secs", x)}
          />
        </div>
      </Card>
      <div className="flex flex-col gap-4">
        <Card title="Behaviour">
          <div className="space-y-4">
            <Toggle label="Check Tailscale" hint="Also check that Tailscale's control server is reachable" value={v.check_tailscale} onChange={(x) => set("check_tailscale", x)} />
            <Toggle label="Notifications" hint="Tell me when the connection drops and comes back" value={v.notifications} onChange={(x) => set("notifications", x)} />
            {s.platform === "linux" ? (
              <div className="flex items-center gap-4">
                <div className="flex-1">
                  <div className="text-sm font-medium">Start at boot</div>
                  <div className="text-xs text-muted-foreground">
                    Managed by systemd: <code>sudo systemctl enable --now lifeline</code>
                  </div>
                </div>
              </div>
            ) : (
              <Toggle label="Start with Windows" hint="Launch Lifeline into the tray when you sign in" value={s.autostart} onChange={(x) => send({ cmd: "autostart", value: x })} />
            )}
          </div>
        </Card>
        <Card>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              onClick={() => {
                send({ cmd: "saveSettings", value: v })
                setSaved(true)
              }}
            >
              Save settings
            </Button>
            <Button variant="ghost" onClick={() => setV(s.settings)}>
              Reset
            </Button>
            {s.platform === "linux" ? (
              <code className="ml-auto text-xs text-muted-foreground">{s.dataDir}/config.toml</code>
            ) : (
              <Button variant="ghost" className="ml-auto" onClick={() => send({ cmd: "openSettingsFile" })}>
                <FileText /> Edit config.toml
              </Button>
            )}
          </div>
          {saved && <div className="mt-3 text-sm text-emerald-400">Saved. Lifeline applies it on the next check.</div>}
        </Card>
      </div>
    </div>
  )
}

function Num(p: { label: string; hint: string; unit?: string; value: number; min: number; max: number; onChange: (v: number) => void }) {
  const clamp = (x: number) => Math.min(p.max, Math.max(p.min, x))
  return (
    <div className="flex items-center gap-4">
      <div className="flex-1">
        <div className="text-sm font-medium">{p.label}</div>
        <div className="text-xs text-muted-foreground">{p.hint}</div>
      </div>
      <div className="flex items-center rounded-lg border border-white/10 bg-white/[0.03]">
        <button className="px-3 py-1.5 text-muted-foreground hover:text-foreground" onClick={() => p.onChange(clamp(p.value - 1))}>
          −
        </button>
        <input
          className="w-12 bg-transparent text-center text-sm tabular-nums outline-none"
          value={p.value}
          onChange={(e) => {
            const n = parseInt(e.target.value, 10)
            if (!Number.isNaN(n)) p.onChange(clamp(n))
          }}
        />
        <button className="px-3 py-1.5 text-muted-foreground hover:text-foreground" onClick={() => p.onChange(clamp(p.value + 1))}>
          +
        </button>
      </div>
      <span className="w-9 text-xs text-muted-foreground">{p.unit}</span>
    </div>
  )
}

function Toggle({ label, hint, value, onChange }: { label: string; hint: string; value: boolean; onChange: (v: boolean) => void }) {
  return (
    <button className="flex w-full items-center gap-4 text-left" onClick={() => onChange(!value)}>
      <div className="flex-1">
        <div className="text-sm font-medium">{label}</div>
        <div className="text-xs text-muted-foreground">{hint}</div>
      </div>
      <span className={cn("relative h-6 w-11 rounded-full transition-colors", value ? "bg-[var(--mood)]" : "bg-white/15")}>
        <span className={cn("absolute top-0.5 size-5 rounded-full bg-white shadow transition-all", value ? "left-[22px]" : "left-0.5")} />
      </span>
    </button>
  )
}
