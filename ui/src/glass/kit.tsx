// Building blocks for the Glass design. Screens (Overview, Activity,
// Settings) compose these; keep visual decisions here.

import type { CSSProperties, ReactNode } from "react"
import { cn } from "@/lib/utils"
import type { Mood, State } from "@/lib/bridge"

/** Apple system colours (dark appearance) per mood, plus two companion hues
 *  for the wallpaper. */
export const MOOD: Record<Mood, { color: string; c2: string; c3: string; word: string }> = {
  online: { color: "#1ED760", c2: "#2DD4BF", c3: "#4AA3FF", word: "Connected" },
  limited: { color: "#FFB224", c2: "#F472B6", c3: "#C084FC", word: "Limited" },
  offline: { color: "#FF5A5F", c2: "#FFB224", c3: "#C084FC", word: "Offline" },
  reviving: { color: "#C084FC", c2: "#F472B6", c3: "#8B8CFF", word: "Reviving" },
  paused: { color: "#8E8E93", c2: "#8B8CFF", c3: "#2DD4BF", word: "Paused" },
  starting: { color: "#4AA3FF", c2: "#8B8CFF", c3: "#2DD4BF", word: "Starting" },
}

export const SYS = {
  green: "#1ED760",
  orange: "#FFB224",
  red: "#FF5A5F",
  purple: "#C084FC",
  blue: "#4AA3FF",
  indigo: "#8B8CFF",
  teal: "#2DD4BF",
  pink: "#F472B6",
  gray: "#8E8E93",
}

/** A content platter. `title` renders an Apple-style section header above
 *  it (outside the glass), like grouped lists in Settings. */
export function Panel({
  title,
  accessory,
  children,
  className,
  style,
  padded = true,
  glow,
}: {
  title?: string
  accessory?: ReactNode
  children: ReactNode
  className?: string
  style?: CSSProperties
  padded?: boolean
  /** Soft wash of the status colour in the corner (use on one hero panel). */
  glow?: boolean
}) {
  return (
    <section className="flex min-w-0 flex-col">
      {(title || accessory) && (
        <div className="flex items-end">
          {title && <h3 className="g-section-label">{title}</h3>}
          {accessory && <div className="ml-auto pb-1.5">{accessory}</div>}
        </div>
      )}
      <div className={cn("g-panel g-fade-in flex-1", glow && "g-glow", padded && "p-4", className)} style={style}>
        {children}
      </div>
    </section>
  )
}

/** Capsule button in glass (secondary) or tinted glass (primary). */
export function Capsule({
  children,
  onClick,
  primary,
  tint,
  icon,
  className,
  title,
}: {
  children?: ReactNode
  onClick?: () => void
  primary?: boolean
  tint?: string
  icon?: ReactNode
  className?: string
  title?: string
}) {
  return (
    <button
      title={title}
      onClick={onClick}
      className={cn(
        "g-press inline-flex h-8 items-center gap-1.5 rounded-full px-3.5 text-[12.5px] font-medium whitespace-nowrap",
        primary ? (tint ? "g-tint font-semibold" : "g-solid font-semibold") : "g-glass text-[var(--g-label)]",
        !children && "w-8 justify-center px-0",
        className,
      )}
      style={tint ? ({ "--tint": tint } as CSSProperties) : undefined}
    >
      {icon && <span className="[&>svg]:size-[15px] [&>svg]:stroke-[2.2]">{icon}</span>}
      {children}
    </button>
  )
}

/** iOS switch: 51×31, green when on. */
export function Switch({ value, onChange, label }: { value: boolean; onChange: (v: boolean) => void; label?: string }) {
  return (
    <button
      role="switch"
      aria-checked={value}
      aria-label={label}
      onClick={() => onChange(!value)}
      className="relative h-[31px] w-[51px] shrink-0 rounded-full transition-colors duration-300"
      style={{ background: value ? SYS.green : "rgba(120,120,128,0.32)" }}
    >
      <span
        className="absolute top-[2px] size-[27px] rounded-full bg-white shadow-[0_3px_8px_rgba(0,0,0,0.15),0_3px_1px_rgba(0,0,0,0.06)] transition-[left] duration-300"
        style={{ left: value ? 22 : 2, transitionTimingFunction: "cubic-bezier(0.3,1.4,0.5,1)" }}
      />
    </button>
  )
}

/** iOS stepper: value shown beside a − | + pill. */
export function Stepper({
  value,
  min,
  max,
  step = 1,
  unit,
  onChange,
}: {
  value: number
  min: number
  max: number
  step?: number
  unit?: string
  onChange: (v: number) => void
}) {
  const clamp = (x: number) => Math.min(max, Math.max(min, x))
  return (
    <div className="flex items-center gap-3">
      <span className="min-w-[3.5ch] text-right text-[15px] text-[var(--g-label-2)] tabular-nums">
        {value}
        {unit && <span className="ml-0.5">{unit}</span>}
      </span>
      <div className="flex h-8 items-center overflow-hidden rounded-[9px] bg-[rgba(120,120,128,0.24)]">
        <button className="g-press h-full w-[46px] text-lg leading-none disabled:opacity-30" disabled={value <= min} onClick={() => onChange(clamp(value - step))}>
          −
        </button>
        <span className="h-[18px] w-px bg-white/15" />
        <button className="g-press h-full w-[46px] text-lg leading-none disabled:opacity-30" disabled={value >= max} onClick={() => onChange(clamp(value + step))}>
          +
        </button>
      </div>
    </div>
  )
}

/** Rounded-square icon tile, like the ones in iOS Settings rows. */
export function IconTile({ color, children, size = 30 }: { color: string; children: ReactNode; size?: number }) {
  return (
    <span
      className="grid shrink-0 place-items-center rounded-[8px] text-white [&>svg]:size-[17px] [&>svg]:stroke-[2.2]"
      style={{
        width: size,
        height: size,
        background: `linear-gradient(180deg, color-mix(in oklab, ${color} 88%, white 12%), ${color})`,
        boxShadow: "inset 0 1px 0 rgba(255,255,255,.25)",
      }}
    >
      {children}
    </span>
  )
}

/** A row in a grouped inset list. Separators are inset past the icon. */
export function ListRow({
  icon,
  title,
  subtitle,
  trailing,
  onClick,
  last,
}: {
  icon?: ReactNode
  title: ReactNode
  subtitle?: ReactNode
  trailing?: ReactNode
  onClick?: () => void
  last?: boolean
}) {
  const Tag = onClick ? "button" : "div"
  return (
    <Tag onClick={onClick} className={cn("flex w-full items-center gap-3 pl-4 text-left", onClick && "g-press hover:bg-white/[0.03]")}>
      {icon}
      <div className={cn("flex min-h-[52px] flex-1 items-center gap-3 py-2.5 pr-4", !last && "border-b border-[var(--g-separator)]")}>
        <div className="min-w-0 flex-1">
          <div className="g-body">{title}</div>
          {subtitle && <div className="g-foot mt-0.5">{subtitle}</div>}
        </div>
        {trailing}
      </div>
    </Tag>
  )
}

/** A status dot that breathes while things are alive. */
export function Dot({ color, live }: { color: string; live?: boolean }) {
  return (
    <span className="relative inline-flex size-2.5">
      {live && <span className="g-breathe absolute inset-0 rounded-full" style={{ background: color }} />}
      <span className="relative size-2.5 rounded-full" style={{ background: color, boxShadow: `0 0 12px ${color}` }} />
    </span>
  )
}

// ---- formatting helpers ----------------------------------------------------

export function fmtDur(secs: number) {
  const s = Math.max(0, Math.round(secs))
  if (s < 60) return `${s}s`
  if (s < 3600) return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`
  return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`
}
export const clock = (t: number) => new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" })
export const ago = (t: number) => `${fmtDur((Date.now() - t) / 1000)} ago`

export function longestOutage(s: State) {
  let best = 0
  for (const o of s.outages) best = Math.max(best, ((o.end ?? Date.now()) - o.start) / 1000)
  return best ? fmtDur(best) : "—"
}

export function downtimeByHour(s: State) {
  const H = 3600_000
  const end = Math.ceil(Date.now() / H) * H
  return Array.from({ length: 24 }, (_, i) => {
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
}
