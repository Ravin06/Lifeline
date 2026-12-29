// Lifeline for Windows: a tray app.
// Lives in the system tray, checks the connection, and when it drops, switches
// Wi-Fi off and on again, retrying until the network lets you back in.

use super::window;
use crate::{art, config, probe, sys, watchdog, wifi};

use std::sync::mpsc;
use std::time::{Duration, Instant};

use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

use art::{palette, Glyph};
use watchdog::{Cmd, Mood, Snapshot};

enum UserEvent {
    Status(Snapshot),
    Menu(MenuEvent),
    Tray(TrayIconEvent),
    /// A message from the app window's UI.
    Ipc(String),
    /// Open (or focus) the app window.
    ShowWindow,
    /// Fallback in case the page never reports that it's ready.
    RevealWindow,
}

const ICON_SIZE: u32 = 32;
const SWEEP_FRAMES: usize = 14;

struct Icons {
    online: Icon,
    limited: Icon,
    offline: Icon,
    paused: Icon,
    starting: Icon,
    reviving: Vec<Icon>,
}

fn icon(color: art::Rgb, glyph: Glyph, sweep: Option<f32>) -> Icon {
    Icon::from_rgba(art::render(ICON_SIZE, color, glyph, sweep), ICON_SIZE, ICON_SIZE).expect("icon")
}

impl Icons {
    fn new() -> Self {
        Icons {
            online: icon(palette::ONLINE, Glyph::Pulse, None),
            limited: icon(palette::LIMITED, Glyph::Pulse, None),
            offline: icon(palette::OFFLINE, Glyph::Flatline, None),
            paused: icon(palette::PAUSED, Glyph::Paused, None),
            starting: icon(palette::STARTING, Glyph::Pulse, None),
            reviving: (0..SWEEP_FRAMES)
                .map(|i| icon(palette::REVIVING, Glyph::Pulse, Some(-0.2 + 1.4 * i as f32 / SWEEP_FRAMES as f32)))
                .collect(),
        }
    }
    fn for_mood(&self, m: Mood) -> &Icon {
        match m {
            Mood::Online => &self.online,
            Mood::Limited => &self.limited,
            Mood::Offline => &self.offline,
            Mood::Paused => &self.paused,
            Mood::Starting => &self.starting,
            Mood::Reviving => &self.reviving[0],
        }
    }
}

fn write_app_icon() -> std::path::PathBuf {
    let path = config::data_dir().join("lifeline.ico");
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [32u32, 64, 256] {
        let img = ico::IconImage::from_rgba_data(size, size, art::render(size, palette::ONLINE, Glyph::Pulse, None));
        if let Ok(entry) = ico::IconDirEntry::encode(&img) {
            dir.add_entry(entry);
        }
    }
    if let Ok(f) = std::fs::File::create(&path) {
        let _ = dir.write(f);
    }
    path
}

/// `lifeline.exe --diagnose`: read-only self-test (never toggles anything),
/// written to diagnose.txt in the data folder.
fn diagnose() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let (cfg, _, err) = config::load();
    let t = Instant::now();
    let r = probe::check(&cfg);
    let mut out = format!(
        "Lifeline diagnose\nconfig error: {err:?}\nprobe ({} ms): {r:#?}\nneeds recovery: {}\n",
        t.elapsed().as_millis(),
        r.needs_recovery()
    );
    out += &format!("wifi: {:#?}\n", wifi::primary());
    out += &format!("radio access: {:?}\n", wifi::radio_access());
    out += &format!("vpn: {:?}\n", crate::vpn::active());
    out += &format!("tailscale: {:?}\n", crate::tailscale::check());
    {
        use crate::forensics::plat;
        let alias = wifi::primary().map(|w| w.alias).unwrap_or_default();
        let link = plat::link(&alias);
        out += &format!("power: {:?}\nradios: {:?}\nlink: {:?}\n", plat::power(), plat::radio(), link);
        if let Some(g) = &link.gateway {
            out += &format!("router answers: {}\n", plat::gateway_alive(g));
        }
        out += &format!("boot: {}\nlast heartbeat: {:?}\n", plat::boot_time_ms(), crate::forensics::read_heartbeat());
        let day = chrono::Local::now().timestamp_millis() - 3 * 86_400_000;
        out += &format!("system events (3 days): {:?}\n", plat::system_events(day));
    }
    out += &format!("radio off: {}\nadmin: {}\nautostart: {}\n", wifi::radio_is_off(), sys::is_admin(), sys::autostart_enabled());
    let path = config::data_dir().join("diagnose.txt");
    let _ = std::fs::write(&path, out);

    // Also dump the app window's state after a few real checks.
    let (_tx, rx) = mpsc::channel();
    let mut w = watchdog::Watchdog::new(rx, Box::new(|_| {}));
    for _ in 0..3 {
        w.tick();
    }
    let _ = std::fs::write(config::data_dir().join("diagnose-state.json"), w.last_json());
}

/// `lifeline.exe --preview-window`: opens the app window with one real check
/// and no watchdog (never touches Wi-Fi). Used to check the UI.
fn preview_window() {
    let (_tx, rx) = mpsc::channel();
    let mut w = watchdog::Watchdog::new(rx, Box::new(|_| {}));
    w.tick();
    let json = w.last_json();
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let mut ctx = window::web_context();
    let mut app = None;
    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                let p = std::sync::Mutex::new(proxy.clone());
                app = window::AppWindow::open(target, &mut ctx, &json, move |m| {
                    let _ = p.lock().map(|p| p.send_event(UserEvent::Ipc(m)));
                })
                .ok();
            }
            Event::UserEvent(UserEvent::Ipc(m)) if m.contains("ready") => {
                if let Some(a) = &app {
                    a.reveal();
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                app.take();
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

pub fn main() {
    // The updater runs a new version with this to see that it works.
    if std::env::args().any(|a| a == "--version") {
        println!("lifeline {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if std::env::args().any(|a| a == "--diagnose") {
        diagnose();
        return;
    }
    if std::env::args().any(|a| a == "--preview-window") {
        preview_window();
        return;
    }
    super::update::wait_for_old_version();
    if !sys::claim_single_instance() {
        // Already running: ask that copy to show its window instead.
        sys::signal_show_window();
        return;
    }
    let start_hidden = std::env::args().any(|a| a == "--tray");

    let icon_path = write_app_icon();
    sys::register_notification_identity(&icon_path);
    sys::refresh_autostart_path();

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    // Watchdog thread.
    let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
    {
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            // WinRT (the Wi-Fi radio API) needs COM on this thread.
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let publish = Box::new(move |s: Snapshot| {
                let _ = proxy.send_event(UserEvent::Status(s));
            });
            watchdog::Watchdog::new(cmd_rx, publish).run();
        });
    }

    // Instant network-change detection feeds the watchdog.
    {
        let (net_tx, net_rx) = mpsc::channel::<()>();
        sys::watch_network_changes(net_tx);
        let cmd_tx = cmd_tx.clone();
        std::thread::spawn(move || {
            while net_rx.recv().is_ok() {
                if cmd_tx.send(Cmd::NetChanged).is_err() {
                    break;
                }
            }
        });
    }

    // A second launch of Lifeline.exe opens the window here.
    {
        let p = std::sync::Mutex::new(proxy.clone());
        sys::listen_for_show_window(move || {
            let _ = p.lock().map(|p| p.send_event(UserEvent::ShowWindow));
        });
    }

    {
        let p = std::sync::Mutex::new(proxy.clone());
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let _ = p.lock().map(|p| p.send_event(UserEvent::Menu(e)));
        })));
        let p = std::sync::Mutex::new(proxy.clone());
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            let _ = p.lock().map(|p| p.send_event(UserEvent::Tray(e)));
        }));
    }

    // Menu.
    let m_headline = MenuItem::new("Lifeline · starting…", false, None);
    let m_wifi = MenuItem::new("Wi-Fi: —", false, None);
    let m_tailscale = MenuItem::new("Tailscale: —", false, None);
    let m_last = MenuItem::new("Last check: —", false, None);
    let m_stats = MenuItem::new("Uptime —", false, None);
    let m_open = MenuItem::new("Open Lifeline", true, None);
    let m_check = MenuItem::new("Check now", true, None);
    let m_revive = MenuItem::new("Revive Wi-Fi now", true, None);
    let m_pause = CheckMenuItem::new("Pause monitoring", true, false, None);
    let m_log = MenuItem::new("Open log", true, None);
    let m_autostart = CheckMenuItem::new("Start with Windows", true, sys::autostart_enabled(), None);
    let m_quit = MenuItem::new("Quit Lifeline", true, None);

    let menu = Menu::new();
    let _ = menu.append_items(&[
        &m_headline,
        &m_wifi,
        &m_tailscale,
        &m_last,
        &m_stats,
        &PredefinedMenuItem::separator(),
        &m_open,
        &m_check,
        &m_revive,
        &m_pause,
        &PredefinedMenuItem::separator(),
        &m_log,
        &m_autostart,
        &PredefinedMenuItem::separator(),
        &m_quit,
    ]);

    let icons = Icons::new();
    let mut tray = None;
    let mut mood = Mood::Starting;
    let mut frame = 0usize;
    let mut last_json = String::from("null");
    let mut web_ctx = window::web_context();
    let mut app: Option<window::AppWindow> = None;

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;

        let mut show_window = false;
        match event {
            Event::NewEvents(StartCause::Init) => {
                tray = TrayIconBuilder::new()
                    .with_menu(Box::new(menu.clone()))
                    .with_menu_on_left_click(false)
                    .with_tooltip("Lifeline · starting…")
                    .with_icon(icons.starting.clone())
                    .build()
                    .ok();
                show_window = !start_hidden;
            }
            Event::UserEvent(UserEvent::Status(s)) if s.quit => {
                app.take();
                tray.take();
                *control_flow = ControlFlow::Exit;
                return;
            }
            Event::UserEvent(UserEvent::Status(s)) => {
                if let Some(t) = &tray {
                    if s.mood != mood && s.mood != Mood::Reviving {
                        let _ = t.set_icon(Some(icons.for_mood(s.mood).clone()));
                    }
                    let tip = format!("Lifeline · {}", s.headline);
                    let _ = t.set_tooltip(Some(tip.chars().take(120).collect::<String>()));
                }
                mood = s.mood;
                m_headline.set_text(format!("Lifeline · {}", s.headline));
                m_wifi.set_text(&s.wifi);
                m_tailscale.set_text(&s.tailscale);
                m_last.set_text(&s.last_check);
                m_stats.set_text(&s.stats);
                m_pause.set_checked(s.mood == Mood::Paused);
                last_json = s.json;
                if let Some(a) = &app {
                    a.push_state(&last_json);
                }
            }
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }))
            | Event::UserEvent(UserEvent::ShowWindow) => show_window = true,
            Event::UserEvent(UserEvent::Tray(_)) => {}
            Event::UserEvent(UserEvent::RevealWindow) => {
                if let Some(a) = &app {
                    if !a.window.is_visible() {
                        a.reveal();
                    }
                }
            }
            Event::UserEvent(UserEvent::Ipc(msg)) => {
                let v: serde_json::Value = serde_json::from_str(&msg).unwrap_or_default();
                let flag = v["value"].as_bool().unwrap_or(false);
                match v["cmd"].as_str().unwrap_or("") {
                    "ready" => {
                        if let Some(a) = &app {
                            a.push_state(&last_json);
                            a.reveal();
                        }
                    }
                    "check" => {
                        let _ = cmd_tx.send(Cmd::CheckNow);
                    }
                    "revive" => {
                        let _ = cmd_tx.send(Cmd::ReviveNow);
                    }
                    "pause" => {
                        let _ = cmd_tx.send(Cmd::SetPaused(flag));
                    }
                    "autostart" => {
                        if sys::set_autostart(flag).is_ok() {
                            m_autostart.set_checked(flag);
                        }
                        let _ = cmd_tx.send(Cmd::Refresh);
                    }
                    "openLog" => sys::open_in_notepad(&config::data_dir().join("lifeline.log")),
                    "openSettingsFile" => sys::open_in_notepad(&config::config_path()),
                    "saveSettings" => {
                        let _ = cmd_tx.send(Cmd::SaveSettings(v["value"].clone()));
                    }
                    _ => {}
                }
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                let id = e.id();
                if id == m_open.id() {
                    show_window = true;
                } else if id == m_check.id() {
                    let _ = cmd_tx.send(Cmd::CheckNow);
                } else if id == m_revive.id() {
                    let _ = cmd_tx.send(Cmd::ReviveNow);
                } else if id == m_pause.id() {
                    let _ = cmd_tx.send(Cmd::SetPaused(m_pause.is_checked()));
                } else if id == m_log.id() {
                    sys::open_in_notepad(&config::data_dir().join("lifeline.log"));
                } else if id == m_autostart.id() {
                    let want = m_autostart.is_checked();
                    if sys::set_autostart(want).is_err() {
                        m_autostart.set_checked(!want);
                    }
                    let _ = cmd_tx.send(Cmd::Refresh);
                } else if id == m_quit.id() {
                    crate::forensics::mark_clean_exit();
                    app.take();
                    tray.take();
                    *control_flow = ControlFlow::Exit;
                    return;
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                // Closing the window only hides Lifeline back into the tray.
                app.take();
            }
            _ => {}
        }

        if show_window {
            match &app {
                Some(a) => a.reveal(),
                None => {
                    let p = std::sync::Mutex::new(proxy.clone());
                    match window::AppWindow::open(target, &mut web_ctx, &last_json, move |msg| {
                        let _ = p.lock().map(|p| p.send_event(UserEvent::Ipc(msg)));
                    }) {
                        Ok(a) => {
                            app = Some(a);
                            let p = proxy.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(2500));
                                let _ = p.send_event(UserEvent::RevealWindow);
                            });
                        }
                        Err(e) => sys::notify("Lifeline couldn't open its window", &e),
                    }
                }
            }
        }

        super::update::WINDOW_OPEN.store(app.is_some(), std::sync::atomic::Ordering::SeqCst);

        // Animate the tray icon while a revive attempt is running.
        if mood == Mood::Reviving {
            if let Some(t) = &tray {
                frame = (frame + 1) % SWEEP_FRAMES;
                let _ = t.set_icon(Some(icons.reviving[frame].clone()));
            }
            *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(110));
        }
    });
}
