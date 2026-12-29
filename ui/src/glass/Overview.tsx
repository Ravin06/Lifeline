// Glass Overview: a hero platter (status + live latency), four widget-style
// stat tiles, and downtime by hour. Content sits on quiet platters; colour
// always comes with a word or a symbol, never alone.

import { useMemo, type CSSProperties, type ReactNode } from "react";
import { curveMonotoneX } from "d3-shape";
import {
  Activity,
  Clock,
  Gauge as GaugeIcon,
  HeartPulse,
  Lock,
  Timer,
  Wifi,
  WifiOff,
  Zap,
} from "lucide-react";

import { LiveLineChart } from "@/components/charts/live-line-chart";
import { LiveLine } from "@/components/charts/live-line";
import { LiveXAxis } from "@/components/charts/live-x-axis";
import { LiveYAxis } from "@/components/charts/live-y-axis";
import { Gauge } from "@/components/charts/gauge";
import { BarChart } from "@/components/charts/bar-chart";
import { Bar } from "@/components/charts/bar";
import { BarXAxis } from "@/components/charts/bar-x-axis";
import { Grid } from "@/components/charts/grid";
import { ChartTooltip } from "@/components/charts/tooltip";
import { AreaSparkline, BarSparkline } from "@/components/charts/sparkline";
import type { State } from "@/lib/bridge";
import { cn } from "@/lib/utils";
import {
  Dot,
  IconTile,
  MOOD,
  Panel,
  SYS,
  ago,
  clock,
  downtimeByHour,
  fmtDur,
  longestOutage,
} from "./kit";

/** SF Rounded for big numerals, falling back to the display face. */
const ROUNDED: CSSProperties = {
  fontFamily:
    'ui-rounded, "SF Pro Rounded", -apple-system, BlinkMacSystemFont, "SF Pro Display", "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
};

const TAILSCALE_COLOR = {
  ok: SYS.green,
  warn: SYS.orange,
  bad: SYS.red,
  off: "var(--g-label-2)",
};

export function GlassOverview({ s }: { s: State }) {
  const m = MOOD[s.mood];
  const ok = s.samples.filter((x) => x.ms !== null).map((x) => x.ms as number);
  const avg = ok.length
    ? Math.round(ok.reduce((a, b) => a + b, 0) / ok.length)
    : null;
  const p95 = ok.length
    ? ([...ok].sort((a, b) => a - b)[Math.floor(ok.length * 0.95) - 1] ?? ok[0])
    : null;

  const live = useMemo(
    () =>
      s.samples.slice(-80).map((x) => ({ time: x.t / 1000, value: x.ms ?? 0 })),
    [s.samples],
  );
  const spark = useMemo(
    () => s.samples.slice(-60).map((x, i) => ({ i, value: x.ms ?? 0 })),
    [s.samples],
  );
  const bars = useMemo(() => {
    // Fixed 12 slots (newest on the right) so a few outages don't become slabs.
    const recent = [...s.outages]
      .reverse()
      .slice(-12)
      .map((o) => Math.max(1, o.attempts));
    const pad = Array<number>(12 - recent.length).fill(0);
    return [...pad, ...recent].map((value, i) => ({ i, value }));
  }, [s.outages]);
  const hours = useMemo(() => downtimeByHour(s), [s]);
  const downMin = Math.round(hours.reduce((a, h) => a + h.minutes, 0));

  const down = s.mood === "offline" || s.mood === "reviving";
  const live_ = s.mood !== "paused" && s.mood !== "offline";

  return (
    <>
      {/* ---- Hero ---------------------------------------------------- */}
      <Panel
        padded={false}
        glow
        className="grid overflow-hidden md:grid-cols-[minmax(270px,300px)_1fr]"
      >
        <div className="flex flex-col gap-4 p-5">
          <div>
            <div
              className="flex items-center gap-2 text-[13px] leading-[18px] font-semibold"
              style={{ color: m.color }}
            >
              <Dot color={m.color} live={live_} />
              {m.word}
            </div>
            <h2 className="g-display mt-2 text-[26px] leading-[31px] font-semibold tracking-[-0.025em] text-white text-balance">
              {s.headline}
            </h2>
            <p className="g-sub mt-1.5 text-[15px] leading-[20px]">
              {s.detail}
            </p>
          </div>

          <div className="mt-auto overflow-hidden rounded-[14px] bg-white/[0.05] shadow-[inset_0_1px_0_rgba(255,255,255,.05)]">
            <InfoRow
              icon={
                <IconTile
                  color={s.wifi?.connected ? SYS.blue : SYS.gray}
                  size={28}
                >
                  {s.wifi?.connected ? <Wifi /> : <WifiOff />}
                </IconTile>
              }
              label="Wi-Fi"
            >
              {s.wifi
                ? s.wifi.connected
                  ? (s.wifi.ssid ?? "Connected")
                  : "Not connected"
                : "No adapter"}
            </InfoRow>
            {s.vpn && (
              <InfoRow
                icon={
                  <IconTile color={SYS.indigo} size={28}>
                    <Lock />
                  </IconTile>
                }
                label="VPN"
              >
                <span className="truncate">{s.vpn}</span>
                {s.vpnWaitSecs != null && (
                  <span
                    className="ml-1.5 shrink-0"
                    style={{ color: SYS.orange }}
                  >
                    · Reconnecting
                  </span>
                )}
              </InfoRow>
            )}
            <InfoRow
              icon={
                <IconTile color="#242424" size={28}>
                  <TailscaleMark />
                </IconTile>
              }
              label="Tailscale"
            >
              {s.tailscale == null ? (
                "—"
              ) : (
                <span
                  className="flex min-w-0 items-center gap-1.5"
                  style={{ color: TAILSCALE_COLOR[s.tailscale.level] }}
                  title={s.tailscale.detail}
                >
                  <span className="size-1.5 shrink-0 rounded-full bg-current" />
                  <span className="truncate">{s.tailscale.label}</span>
                </span>
              )}
            </InfoRow>
            <InfoRow
              icon={
                <IconTile color={SYS.gray} size={28}>
                  <Clock />
                </IconTile>
              }
              label="Last check"
              last
            >
              <span className="tabular-nums">
                {s.lastCheck ? clock(s.lastCheck) : "—"}
              </span>
            </InfoRow>
          </div>
        </div>

        <div className="flex min-w-0 flex-col border-t border-[var(--g-separator)] pt-5 pr-3 pb-3 md:border-t-0 md:border-l md:border-l-white/[0.06]">
          <div className="flex items-start justify-between px-5">
            <div>
              <div className="g-headline">Live latency</div>
              <div className="g-foot mt-0.5">Last 15 minutes</div>
            </div>
            <div className="text-right">
              <div
                className="g-display text-[28px] leading-[32px] font-semibold tracking-[-0.02em] tabular-nums"
                style={ROUNDED}
              >
                {s.latencyMs ?? "—"}
                {s.latencyMs != null && (
                  <span className="ml-1 text-[15px] font-medium text-[var(--g-label-2)]">
                    ms
                  </span>
                )}
              </div>
              <div className="g-foot">Now</div>
            </div>
          </div>
          <div className="mt-2 flex-1">
            <LiveLineChart
              data={live}
              value={s.latencyMs ?? 0}
              window={900}
              margin={{ right: 64, left: 40, top: 16, bottom: 28 }}
              style={{ height: 200 }}
              paused={s.mood === "paused"}
            >
              <LiveLine
                dataKey="value"
                curve={curveMonotoneX}
                formatValue={(v) => `${Math.round(v)} ms`}
              />
              <LiveXAxis />
              <LiveYAxis
                allowDecimals={false}
                formatValue={(v) => `${Math.round(v)}`}
              />
            </LiveLineChart>
          </div>
        </div>
      </Panel>

      {/* ---- Widgets ------------------------------------------------- */}
      <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
        <Widget icon={<GaugeIcon />} color={m.color} title="Uptime">
          <div className="-mb-1 flex flex-1 items-center justify-center">
            <div className="w-[150px]">
              <Gauge
                value={s.uptimePct}
                centerValue={s.uptimePct / 100}
                defaultLabel="Since start"
                totalNotches={36}
                formatOptions={{ style: "percent", maximumFractionDigits: 1 }}
                width={184}
                height={146}
                arcStyle="solid"
                arcThickness={0.09}
                activeFill="var(--mood)"
                inactiveFill="rgba(235,235,245,0.12)"
              />
            </div>
          </div>
        </Widget>

        <Widget icon={<Activity />} color={SYS.teal} title="Latency">
          <Big value={avg} unit="ms" caption="Average" />
          <div className="mt-3 flex gap-5">
            <Mini label="Now" value={s.latencyMs} />
            <Mini label="95th pct." value={p95} />
          </div>
          <div className="mt-auto pt-3">
            <AreaSparkline
              data={spark}
              dataKey="value"
              height={36}
              color={SYS.teal}
              animate={false}
            />
          </div>
        </Widget>

        <Widget icon={<HeartPulse />} color={SYS.purple} title="Recoveries">
          <Big value={s.recoveries} caption="Fixed automatically" />
          <div className="mt-auto pt-3">
            <BarSparkline
              data={bars}
              dataKey="value"
              height={40}
              color={SYS.purple}
              barRadius={3}
              barGap={4}
              yDomain={[0, undefined]}
              animate={false}
            />
            <div className="g-foot mt-1.5 text-[11px] leading-[13px] text-[var(--g-label-3)]">
              Revive attempts per outage
            </div>
          </div>
        </Widget>

        {down ? (
          <Widget icon={<Zap />} color={m.color} title="Right now">
            <Big value={s.attempts} caption="Revive attempts so far" />
            <div className="mt-auto pt-3">
              <Pair label="Down for">
                {s.outageSecs != null ? fmtDur(s.outageSecs) : "—"}
              </Pair>
              <Pair label="Next try" last>
                {s.nextRetrySecs != null ? `In ${s.nextRetrySecs}s` : "Now"}
              </Pair>
            </div>
          </Widget>
        ) : (
          <Widget icon={<Timer />} color={SYS.orange} title="Outages">
            <Big value={s.outages.length} caption="Since start" />
            <div className="mt-auto pt-3">
              <Pair label="Longest">{longestOutage(s)}</Pair>
              <Pair label="Last" last>
                {s.outages[0] ? ago(s.outages[0].start) : "Never"}
              </Pair>
            </div>
          </Widget>
        )}
      </div>

      {/* ---- Downtime by hour --------------------------------------- */}
      <Panel
        title="Downtime by hour"
        accessory={
          <span className="g-foot pr-4">
            Last 24 hours ·{" "}
            <span className="text-[var(--g-label)] tabular-nums">
              {downMin} min
            </span>{" "}
            total
          </span>
        }
        className="px-4 pt-5 pb-3"
      >
        <BarChart data={hours} xDataKey="hour" aspectRatio="7 / 1">
          <Grid horizontal />
          <Bar dataKey="minutes" fill={SYS.red} lineCap="round" />
          <BarXAxis />
          <ChartTooltip />
        </BarChart>
      </Panel>
    </>
  );
}

// ---------------------------------------------------------------------------

function InfoRow({
  icon,
  label,
  children,
  last,
}: {
  icon: ReactNode;
  label: string;
  children: ReactNode;
  last?: boolean;
}) {
  return (
    <div className="flex items-center gap-3 pl-3">
      {icon}
      <div
        className={cn(
          "flex min-h-[44px] min-w-0 flex-1 items-center gap-3 pr-3.5",
          !last && "border-b border-[var(--g-separator)]",
        )}
      >
        <span className="text-[15px] leading-[20px]">{label}</span>
        <span className="ml-auto flex min-w-0 items-center justify-end truncate text-[15px] leading-[20px] text-[var(--g-label-2)]">
          {children}
        </span>
      </div>
    </div>
  );
}

/** A widget-style tile: coloured symbol + title, then a big number. */
function Widget({
  icon,
  color,
  title,
  children,
}: {
  icon: ReactNode;
  color: string;
  title: string;
  children: ReactNode;
}) {
  return (
    <div className="g-panel g-fade-in flex min-h-[168px] min-w-0 flex-col p-3.5">
      <div
        className="flex items-center gap-1.5 text-[13px] leading-[18px] font-semibold"
        style={{ color }}
      >
        <span className="[&>svg]:size-[15px] [&>svg]:stroke-[2.4]">{icon}</span>
        {title}
      </div>
      <div className="mt-2.5 flex flex-1 flex-col">{children}</div>
    </div>
  );
}

function Big({
  value,
  unit,
  caption,
}: {
  value: number | null;
  unit?: string;
  caption: string;
}) {
  return (
    <div>
      <div
        className="g-display text-[28px] leading-[32px] font-semibold tracking-[-0.02em] text-white tabular-nums"
        style={ROUNDED}
      >
        {value ?? "—"}
        {unit && value != null && (
          <span className="ml-1 text-[17px] font-semibold text-[var(--g-label-2)]">
            {unit}
          </span>
        )}
      </div>
      <div className="g-foot mt-0.5">{caption}</div>
    </div>
  );
}

function Mini({ label, value }: { label: string; value: number | null }) {
  return (
    <div>
      <div
        className="text-[17px] leading-[22px] font-semibold tabular-nums"
        style={ROUNDED}
      >
        {value ?? "—"}
        {value != null && (
          <span className="ml-0.5 text-[12px] font-medium text-[var(--g-label-2)]">
            ms
          </span>
        )}
      </div>
      <div className="g-foot text-[11px] leading-[13px]">{label}</div>
    </div>
  );
}

function Pair({
  label,
  children,
  last,
}: {
  label: string;
  children: ReactNode;
  last?: boolean;
}) {
  return (
    <div
      className={cn(
        "flex items-center py-2 text-[13px] leading-[18px]",
        !last && "border-b border-[var(--g-separator)]",
      )}
    >
      <span className="text-[var(--g-label-2)]">{label}</span>
      <span className="ml-auto font-medium tabular-nums">{children}</span>
    </div>
  );
}

/** Tailscale's logo: a 3×3 dot grid whose solid dots form a "T". */
function TailscaleMark() {
  const solid = new Set([3, 4, 5, 7])
  return (
    <svg viewBox="0 0 24 24" aria-hidden className="!size-[18px]">
      {Array.from({ length: 9 }, (_, i) => (
        <circle key={i} cx={4.5 + (i % 3) * 7.5} cy={4.5 + Math.floor(i / 3) * 7.5} r={2.9} fill="#fff" opacity={solid.has(i) ? 1 : 0.22} />
      ))}
    </svg>
  )
}
