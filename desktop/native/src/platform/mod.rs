//! The few things Slint leaves to each system: where the taskbar is, where clicks may land,
//! keeping the panel out of the taskbar, one Watcher at a time, and opening links.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use slint::ComponentHandle;

/// A screen's work area (the part the taskbar leaves free) in physical pixels.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    /// The taskbar is along the top, so the panel opens downward.
    pub taskbar_top: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Screen { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0, scale: 1.0, taskbar_top: false }
    }
}

/// Slint on winit, drawn with OpenGL. On Linux, X11 only: under Wayland a window can't place
/// itself next to the tray, so Watcher runs through XWayland there.
pub fn select_backend() {
    let selector = || {
        let s = slint::BackendSelector::new().with_winit_window_attributes_hook(attributes);
        #[cfg(target_os = "linux")]
        let s = {
            use winit::platform::x11::EventLoopBuilderExtX11;
            let mut builder = winit::event_loop::EventLoop::<slint::winit_030::SlintEvent>::with_user_event();
            builder.with_x11();
            s.with_winit_event_loop_builder(builder)
        };
        s
    };
    if let Err(e) = selector().backend_name("winit".into()).renderer_name("femtovg".into()).select() {
        eprintln!("Watcher couldn't use OpenGL, trying the default renderer: {e}");
        let _ = selector().select();
    }
}

fn attributes(a: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    let a = a.with_transparent(true).with_decorations(false).with_resizable(false).with_title("Watcher");
    system_attributes(a)
}

/// Calls `f` when the panel gains or loses keyboard focus.
pub fn watch_focus(panel: &crate::Panel, f: impl Fn(bool) + 'static) {
    panel.window().on_winit_window_event(move |_, event| {
        if let winit::event::WindowEvent::Focused(focused) = event {
            f(*focused);
        }
        EventResult::Propagate
    });
}

/// Opens a session link in its app. Only the agents' own schemes and https, so a session file
/// can't make Watcher launch anything else.
pub fn open_url(url: &str) {
    if !allowed(url) {
        eprintln!("Watcher didn't open a link it doesn't recognize");
        return;
    }
    if let Err(e) = launch(url) {
        eprintln!("Watcher couldn't open the session: {e}");
    }
}

fn allowed(url: &str) -> bool {
    const ALLOWED: [&str; 5] = ["claude://", "codex://", "cursor://", "antigravity://", "https://"];
    ALLOWED.iter().any(|p| url.len() >= p.len() && url.is_char_boundary(p.len()) && url[..p.len()].eq_ignore_ascii_case(p))
        && url.len() < 4096
        && !url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"')
}

/// The winit window, from inside the event loop.
pub fn with_window<T>(w: &slint::Window, f: impl FnOnce(&winit::window::Window) -> T) -> Option<T> {
    w.with_winit_window(f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_known_links() {
        let ok = super::allowed;
        assert!(ok("claude://resume?session=1"));
        assert!(ok("https://chatgpt.com/codex/tasks/x"));
        assert!(!ok("file:///etc/passwd"));
        assert!(!ok("javascript:alert(1)"));
        assert!(!ok("https://x y"));
    }
}
