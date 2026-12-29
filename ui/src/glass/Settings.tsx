import { useState, type ReactNode } from "react"
import { Bell, Check, Clock, CloudDownload, FileText, Hourglass, Power, RefreshCw, RotateCcw, Shield, ShieldCheck, Timer, Wrench, Zap } from "lucide-react"

import { send, type Settings, type State } from "@/lib/bridge"
import { Capsule, IconTile, ListRow, Panel, SYS, Stepper, Switch } from "./kit"

const PINK = "#FF375F"

function Code({ children }: { children: ReactNode }) {
  return (
    <code className="rounded-[5px] bg-white/[0.07] px-1.5 py-px font-mono text-[11.5px] text-[var(--g-label-2)]">{children}</code>
  )
}

/** A grouped inset list: header outside the platter, footer text below it. */
function Group({ title, footer, children }: { title: string; footer?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex flex-col">
      <Panel title={title} padded={false} className="overflow-hidden">
        {children}
      </Panel>
      {footer && <p className="g-foot px-4 pt-2 leading-[17px] text-[var(--g-label-3)]">{footer}</p>}
    </div>
  )
}

export function GlassSettings({ s }: { s: State }) {
  const [v, setV] = useState<Settings>(s.settings)
  const [saved, setSaved] = useState(false)
  const set = <K extends keyof Settings>(k: K, val: Settings[K]) => {
    setV({ ...v, [k]: val })
    setSaved(false)
  }
  const linux = s.platform === "linux"
  const dirty = (Object.keys(v) as (keyof Settings)[]).some((k) => v[k] !== s.settings[k])

  return (
    <div className="flex flex-col gap-6">
      <div className="grid items-start gap-6 lg:grid-cols-2">
        <div className="flex flex-col gap-6">
          <Group title="Checking" footer="Lifeline checks the internet on a schedule and only steps in after several failures in a row.">
            <ListRow
              icon={<IconTile color={SYS.blue}><Clock /></IconTile>}
              title="Check every"
              subtitle="How often to check while online"
              trailing={<Stepper value={v.check_interval_secs} min={5} max={300} step={5} unit="s" onChange={(x) => set("check_interval_secs", x)} />}
            />
            <ListRow
              icon={<IconTile color={SYS.orange}><Zap /></IconTile>}
              title="Failures before acting"
              subtitle="Failed checks in a row before reviving"
              trailing={<Stepper value={v.failures_before_recovery} min={1} max={10} onChange={(x) => set("failures_before_recovery", x)} />}
            />
            <ListRow
              icon={<IconTile color={SYS.teal}><ShieldCheck /></IconTile>}
              title="Check Tailscale"
              subtitle="Also check that this machine is connected to it"
              trailing={<Switch label="Check Tailscale" value={v.check_tailscale} onChange={(x) => set("check_tailscale", x)} />}
              last
            />
          </Group>

          <Group
            title="Recovery"
            footer={
              s.admin
                ? "Restarting the adapter is a stronger fix than toggling Wi-Fi. Set it to 0 to never restart."
                : `Restarting the adapter needs Lifeline to run as ${linux ? "root" : "administrator"}. Set it to 0 to never restart.`
            }
          >
            <ListRow
              icon={<IconTile color={SYS.green}><RefreshCw /></IconTile>}
              title="Retry every"
              subtitle="Wi-Fi revive interval while offline"
              trailing={<Stepper value={v.retry_interval_secs} min={10} max={600} step={5} unit="s" onChange={(x) => set("retry_interval_secs", x)} />}
            />
            <ListRow
              icon={<IconTile color={SYS.indigo}><Hourglass /></IconTile>}
              title="Wait after revive"
              subtitle="How long to wait for Wi-Fi to come back"
              trailing={<Stepper value={v.settle_secs} min={5} max={120} step={5} unit="s" onChange={(x) => set("settle_secs", x)} />}
            />
            <ListRow
              icon={<IconTile color={SYS.red}><Power /></IconTile>}
              title="Restart adapter every"
              subtitle={s.admin ? "Every Nth attempt restarts the adapter" : `Needs ${linux ? "root" : "administrator"} rights`}
              trailing={<Stepper value={v.adapter_reset_every} min={0} max={20} unit={v.adapter_reset_every === 1 ? " try" : " tries"} onChange={(x) => set("adapter_reset_every", x)} />}
            />
            <ListRow
              icon={<IconTile color={SYS.teal}><Wrench /></IconTile>}
              title="Fix Tailscale"
              subtitle={
                !v.check_tailscale
                  ? "Needs Check Tailscale"
                  : s.admin
                    ? "Start its service if it stopped, restart it if stuck"
                    : linux
                      ? "Needs root rights"
                      : "Start its service if it stopped"
              }
              trailing={<Switch label="Fix Tailscale" value={v.fix_tailscale} onChange={(x) => set("fix_tailscale", x)} />}
              last
            />
          </Group>
        </div>

        <div className="flex flex-col gap-6">
          <Group
            title="VPN"
            footer="With a VPN on (ProtonVPN, WireGuard…), Lifeline gives it this long to reconnect on its own before touching Wi-Fi. Set it to 0 to turn this off."
          >
            <ListRow
              icon={<IconTile color={SYS.purple}><Shield /></IconTile>}
              title="VPN grace period"
              subtitle={v.vpn_grace_secs === 0 ? "Off" : s.vpn ? `${s.vpn} is active` : "Wait for the VPN to reconnect"}
              trailing={<Stepper value={v.vpn_grace_secs} min={0} max={600} step={15} unit="s" onChange={(x) => set("vpn_grace_secs", x)} />}
              last
            />
          </Group>

          <Group
            title="General"
            footer={
              linux ? (
                <>
                  Settings are stored in <Code>{s.dataDir}/config.toml</Code>.
                </>
              ) : (
                "Settings are stored in config.toml, which you can edit directly for advanced options."
              )
            }
          >
            <ListRow
              icon={<IconTile color={PINK}><Bell /></IconTile>}
              title="Notifications"
              subtitle="Tell me when the connection drops and comes back"
              trailing={<Switch label="Notifications" value={v.notifications} onChange={(x) => set("notifications", x)} />}
            />
            <ListRow
              icon={<IconTile color={SYS.blue}><CloudDownload /></IconTile>}
              title="Update automatically"
              subtitle={(v.auto_update && s.settings.auto_update && s.updateNote) || "Install new versions from GitHub by itself"}
              trailing={<Switch label="Update automatically" value={v.auto_update} onChange={(x) => set("auto_update", x)} />}
            />
            {linux ? (
              <ListRow
                icon={<IconTile color={SYS.gray}><Timer /></IconTile>}
                title="Start at boot"
                subtitle={
                  <span className="leading-[20px]">
                    Managed by systemd: <Code>sudo systemctl enable --now lifeline</Code>
                  </span>
                }
                last
              />
            ) : (
              <ListRow
                icon={<IconTile color={SYS.gray}><Power /></IconTile>}
                title="Start with Windows"
                subtitle="Launch Lifeline into the tray when you sign in"
                trailing={<Switch label="Start with Windows" value={s.autostart} onChange={(x) => send({ cmd: "autostart", value: x })} />}
                last
              />
            )}
          </Group>

          {/* Actions */}
          <div className="flex flex-col gap-3 pt-1">
            <div className="flex flex-wrap items-center gap-2 px-1">
              <Capsule
                primary
                icon={<Check />}
                onClick={() => {
                  send({ cmd: "saveSettings", value: v })
                  setSaved(true)
                }}
              >
                Save settings
              </Capsule>
              <Capsule
                icon={<RotateCcw />}
                onClick={() => {
                  setV(s.settings)
                  setSaved(false)
                }}
              >
                Reset
              </Capsule>
              {!linux && (
                <Capsule className="ml-auto" icon={<FileText />} onClick={() => send({ cmd: "openSettingsFile" })}>
                  Edit config.toml
                </Capsule>
              )}
            </div>
            <div className="g-foot flex min-h-[18px] items-center gap-1.5 px-2" aria-live="polite">
              {saved ? (
                <>
                  <span className="grid size-[15px] place-items-center rounded-full bg-[#1ED760] text-black">
                    <Check className="size-[10px] stroke-[3.5]" />
                  </span>
                  <span className="text-[var(--g-label)]">Saved. Lifeline applies it on the next check.</span>
                </>
              ) : dirty ? (
                <>
                  <span className="size-[7px] rounded-full bg-[#FFB224]" />
                  <span>Unsaved changes</span>
                </>
              ) : (
                null
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  )
}
