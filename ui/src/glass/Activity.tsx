import { useState, type ReactNode } from "react"
import {
  AlertTriangle,
  Check,
  ChevronRight,
  CircleCheck,
  CircleHelp,
  FileText,
  Globe,
  Hand,
  Info,
  Moon,
  Power,
  Router,
  SearchX,
  Shield,
  WifiOff,
  X,
} from "lucide-react"

import { send, type CauseKind, type LogEvent, type Outage, type State } from "@/lib/bridge"
import { cn } from "@/lib/utils"
import { IconTile, Panel, SYS, clock, fmtDur } from "./kit"

const LEVEL: Record<LogEvent["level"], { color: string; icon: ReactNode; label: string }> = {
  ok: { color: SYS.green, icon: <Check />, label: "Recovered" },
  warn: { color: SYS.orange, icon: <AlertTriangle />, label: "Warning" },
  bad: { color: SYS.red, icon: <X />, label: "Problem" },
  info: { color: SYS.blue, icon: <Info />, label: "Info" },
}

/** How each kind of cause looks in the outage list. */
export const CAUSE: Record<CauseKind, { color: string; icon: ReactNode; label: string }> = {
  user: { color: SYS.blue, icon: <Hand />, label: "On this PC" },
  wake: { color: SYS.indigo, icon: <Moon />, label: "After sleep" },
  wifi: { color: SYS.orange, icon: <WifiOff />, label: "Wi-Fi" },
  router: { color: SYS.red, icon: <Router />, label: "Router" },
  upstream: { color: SYS.purple, icon: <Globe />, label: "Internet provider" },
  dns: { color: SYS.teal, icon: <SearchX />, label: "DNS" },
  vpn: { color: SYS.purple, icon: <Shield />, label: "VPN" },
  host: { color: SYS.gray, icon: <Power />, label: "PC was off" },
  unknown: { color: SYS.gray, icon: <CircleHelp />, label: "Unclear" },
}

type Filter = "all" | "problems" | "recoveries"
const FILTERS: { id: Filter; label: string }[] = [
  { id: "all", label: "All" },
  { id: "problems", label: "Problems" },
  { id: "recoveries", label: "Recoveries" },
]
const keep = (f: Filter, e: LogEvent) => f === "all" || (f === "problems" ? e.level === "warn" || e.level === "bad" : e.level === "ok")

const day = (t: number) =>
  new Date(t).toLocaleString([], {
    weekday: "short",
    hour: "2-digit",
    minute: "2-digit",
  })

export function GlassActivity({ s }: { s: State }) {
  const [filter, setFilter] = useState<Filter>("all")
  const events = s.events.filter((e) => keep(filter, e))

  return (
    <div className="grid items-start gap-4 md:grid-cols-[0.85fr_1.35fr]">
      {/* ---- Outages ---- */}
      <div className="flex flex-col">
        {s.lastSession && <LastSession g={s.lastSession} />}
        <Panel title="Outages" padded={false} className="overflow-hidden">
          {s.outages.length === 0 ? (
            <div className="flex flex-col items-center px-6 py-12 text-center">
              <IconTile color={SYS.green} size={52}>
                <CircleCheck className="!size-7" />
              </IconTile>
              <div className="g-headline mt-4">No outages</div>
              <div className="g-sub mt-1 max-w-[30ch]">The connection hasn't dropped since Lifeline started.</div>
            </div>
          ) : (
            <ul>
              {s.outages.map((o, i) => (
                <OutageRow key={o.start} o={o} last={i === s.outages.length - 1} />
              ))}
            </ul>
          )}
        </Panel>
        <p className="g-foot px-4 pt-2 text-[var(--g-label-3)]">
          {s.outages.length > 0
            ? `${s.outages.length} ${s.outages.length === 1 ? "outage" : "outages"} since Lifeline started. Tap one to see why it went down.`
            : "Outages appear here with how long they lasted and how many revive attempts it took."}
        </p>
      </div>

      {/* ---- Activity log ---- */}
      <div className="flex flex-col">
        <Panel title="Activity log" padded={false} className="overflow-hidden">
          <div className="px-3 pt-3 pb-2">
            <Segmented value={filter} onChange={setFilter} />
          </div>
          <ul className="max-h-[560px] overflow-auto pb-1">
            {events.length === 0 && (
              <li className="g-sub px-6 py-10 text-center">
                {filter === "problems"
                  ? "No problems logged."
                  : filter === "recoveries"
                    ? "No recoveries logged yet."
                    : "Nothing logged yet."}
              </li>
            )}
            {events.map((e, i) => {
              const L = LEVEL[e.level]
              return (
                <li key={`${e.t}-${i}`} className="flex items-start gap-3 pl-4">
                  <span className="pt-[11px]" title={L.label}>
                    <IconTile color={L.color} size={24}>
                      <span className="grid place-items-center [&>svg]:size-[14px] [&>svg]:stroke-[2.6]">{L.icon}</span>
                    </IconTile>
                  </span>
                  <div
                    className={cn(
                      "flex flex-1 items-start gap-3 py-2.5 pr-4",
                      i < events.length - 1 && "border-b border-[var(--g-separator)]",
                    )}
                  >
                    <span className="sr-only">{L.label}: </span>
                    <p className="g-body min-w-0 flex-1 pt-[2px] text-[14px] leading-[20px]">{e.text}</p>
                    <time className="shrink-0 pt-[3px] text-[12px] text-[var(--g-label-2)] tabular-nums">{clock(e.t)}</time>
                  </div>
                </li>
              )
            })}
          </ul>
        </Panel>
        <div className="g-foot flex items-center gap-3 px-4 pt-2 text-[var(--g-label-3)]">
          <span className="tabular-nums">
            {events.length} of {s.events.length} {s.events.length === 1 ? "entry" : "entries"}
          </span>
          {s.platform === "linux" ? (
            <span className="ml-auto">
              Live log:{" "}
              <code className="rounded-[5px] bg-white/[0.07] px-1.5 py-px font-mono text-[11.5px] text-[var(--g-label-2)]">
                journalctl -u lifeline -f
              </code>
            </span>
          ) : (
            <button
              onClick={() => send({ cmd: "openLog" })}
              className="g-press ml-auto inline-flex items-center gap-1 text-[13px] font-medium text-[#3AA6FF] hover:text-[#6CBDFF]"
            >
              <FileText className="size-[14px] stroke-[2.2]" />
              Open full log
            </button>
          )}
        </div>
      </div>
    </div>
  )
}

function OutageRow({ o, last }: { o: Outage; last: boolean }) {
  const [open, setOpen] = useState(false)
  const ongoing = o.end == null
  const c = o.cause ? CAUSE[o.cause.kind] : null
  const canOpen = !!o.cause?.evidence.length
  return (
    <li className="pl-4">
      <button
        type="button"
        disabled={!canOpen}
        onClick={() => setOpen((x) => !x)}
        aria-expanded={canOpen ? open : undefined}
        className="flex w-full items-center gap-3 text-left enabled:cursor-pointer"
      >
        <IconTile color={ongoing ? SYS.red : (c?.color ?? SYS.gray)}>{c?.icon ?? <WifiOff />}</IconTile>
        <div
          className={cn(
            "flex min-h-[60px] min-w-0 flex-1 items-center gap-3 py-2.5 pr-4",
            (!last || open) && "border-b border-[var(--g-separator)]",
          )}
        >
          <div className="min-w-0 flex-1">
            <div className="g-body line-clamp-2">{o.cause?.title ?? "Connection lost"}</div>
            <div className="g-foot mt-0.5 tabular-nums">
              {day(o.start)} · {o.attempts === 0 ? "no revive needed" : `${o.attempts} revive ${o.attempts === 1 ? "attempt" : "attempts"}`}
            </div>
          </div>
          {ongoing ? (
            <span className="inline-flex items-center gap-1.5 rounded-full bg-[color-mix(in_oklab,#FF5A5F_22%,transparent)] px-2.5 py-1 text-[12px] font-semibold text-[#FF7A7E]">
              <span className="size-1.5 rounded-full bg-[#FF5A5F]" />
              Ongoing
            </span>
          ) : (
            <span className="text-[15px] text-[var(--g-label-2)] tabular-nums">{fmtDur((o.end! - o.start) / 1000)}</span>
          )}
          {canOpen && (
            <ChevronRight
              className={cn("size-4 shrink-0 text-[var(--g-label-3)] transition-transform duration-200", open && "rotate-90")}
            />
          )}
        </div>
      </button>
      {open && o.cause && (
        <Evidence
          lines={o.cause.evidence}
          label={c?.label}
          className={cn("pr-4 pb-3 pl-[42px]", !last && "border-b border-[var(--g-separator)]")}
        />
      )}
    </li>
  )
}

function Evidence({ lines, label, className }: { lines: string[]; label?: string; className?: string }) {
  return (
    <div className={cn("pt-2.5", className)}>
      {label && <div className="mb-1.5 text-[11px] font-semibold tracking-[0.06em] text-[var(--g-label-3)] uppercase">{label}</div>}
      <ul className="flex flex-col gap-1">
        {lines.map((l) => (
          <li key={l} className="flex gap-2 text-[13px] leading-[18px] text-[var(--g-label-2)]">
            <span className="mt-[7px] size-1 shrink-0 rounded-full bg-[var(--g-label-3)]" />
            {l}
          </li>
        ))}
      </ul>
    </div>
  )
}

/** What happened while Lifeline wasn't running: shutdown, crash, flat battery. */
function LastSession({ g }: { g: NonNullable<State["lastSession"]> }) {
  const color = g.level === "bad" ? SYS.red : g.level === "warn" ? SYS.orange : SYS.gray
  const span = fmtDur((g.to - g.from) / 1000)
  return (
    <div className="mb-5">
      <Panel title="While Lifeline wasn't running">
        <div className="flex items-start gap-3">
          <IconTile color={color}>
            <Power />
          </IconTile>
          <div className="min-w-0 flex-1">
            <div className="g-headline">{g.title}</div>
            <div className="g-foot mt-0.5 tabular-nums">
              {day(g.from)} → {day(g.to)} · {span}
            </div>
          </div>
        </div>
        <Evidence lines={g.evidence} className="pl-[42px]" />
      </Panel>
    </div>
  )
}

/** Apple segmented control: grey track, lighter sliding thumb. */
function Segmented({ value, onChange }: { value: Filter; onChange: (f: Filter) => void }) {
  const idx = FILTERS.findIndex((f) => f.id === value)
  return (
    <div role="tablist" className="relative grid h-8 grid-cols-3 rounded-[9px] bg-[rgba(120,120,128,0.24)] p-[2px]">
      <span
        aria-hidden
        className="absolute top-[2px] bottom-[2px] left-[2px] rounded-[7px] bg-[rgba(99,99,102,0.95)] shadow-[0_3px_8px_rgba(0,0,0,0.12),0_3px_1px_rgba(0,0,0,0.04),inset_0_0.5px_0_rgba(255,255,255,0.18)] transition-transform duration-300"
        style={{
          width: "calc((100% - 4px) / 3)",
          transform: `translateX(${idx * 100}%)`,
          transitionTimingFunction: "cubic-bezier(0.3,1.2,0.5,1)",
        }}
      />
      {FILTERS.map((f) => (
        <button
          key={f.id}
          role="tab"
          aria-selected={f.id === value}
          onClick={() => onChange(f.id)}
          className={cn(
            "relative z-10 text-[13px] transition-colors",
            f.id === value ? "font-semibold text-white" : "font-medium text-[var(--g-label-2)] hover:text-[var(--g-label)]",
          )}
        >
          {f.label}
        </button>
      ))}
    </div>
  )
}
