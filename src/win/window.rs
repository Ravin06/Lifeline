//! The app window: a native window hosting the React + Bklit UI in WebView2.
//!
//! The UI (ui/dist/index.html, one self-contained file) is compiled into the
//! .exe. The window exists only while it's open: closing it frees the WebView,
//! so Lifeline stays tiny while it sits in the tray.

use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Icon, Theme, Window, WindowBuilder};
use wry::{WebContext, WebView, WebViewBuilder};

use crate::art::{self, palette, Glyph};

const UI_HTML: &str = include_str!("../../ui/dist/index.html");

// Field order matters: the WebView must be dropped before its window.
pub struct AppWindow {
    pub webview: WebView,
    pub window: Window,
}

impl AppWindow {
    pub fn open<T: 'static>(
        target: &EventLoopWindowTarget<T>,
        ctx: &mut WebContext,
        state_json: &str,
        on_ipc: impl Fn(String) + 'static,
    ) -> Result<Self, String> {
        let icon = Icon::from_rgba(art::render(64, palette::ONLINE, Glyph::Pulse, None), 64, 64).ok();
        let window = WindowBuilder::new()
            .with_title("Lifeline")
            // Fits a 1366×768 / 1536×864 laptop screen with room to spare.
            .with_inner_size(LogicalSize::new(1000.0, 660.0))
            .with_min_inner_size(LogicalSize::new(800.0, 540.0))
            .with_theme(Some(Theme::Dark))
            .with_window_icon(icon)
            .with_visible(false) // shown once the page says it's ready: no white flash
            .build(target)
            .map_err(|e| e.to_string())?;

        let webview = WebViewBuilder::new_with_web_context(ctx)
            .with_html(UI_HTML)
            .with_initialization_script(format!("window.__LIFELINE_STATE__ = {state_json};"))
            .with_background_color((9, 10, 12, 255))
            .with_devtools(cfg!(debug_assertions))
            .with_ipc_handler(move |req| on_ipc(req.into_body()))
            .build(&window)
            .map_err(|e| e.to_string())?;

        Ok(AppWindow { webview, window })
    }

    pub fn push_state(&self, state_json: &str) {
        let _ = self
            .webview
            .evaluate_script(&format!("window.__lifelineUpdate && window.__lifelineUpdate({state_json});"));
    }

    pub fn reveal(&self) {
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
    }
}

/// Keeps WebView2's cache out of the folder the .exe lives in.
pub fn web_context() -> WebContext {
    WebContext::new(Some(crate::config::data_dir().join("webview")))
}
