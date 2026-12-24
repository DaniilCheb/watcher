//! Linux, through X11 (XWayland under a Wayland session).

use super::Screen;
use slint::winit_030::winit;
use std::cell::{Cell, OnceCell};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask};
use x11rb::rust_connection::RustConnection;

struct X {
    conn: RustConnection,
    root: xproto::Window,
}

thread_local! {
    static XCONN: OnceCell<Option<X>> = const { OnceCell::new() };
    /// The last input region asked for, in logical pixels, for when the window appears.
    static REGION: Cell<Option<(f32, f32, f32, f32)>> = const { Cell::new(None) };
    /// Waits for the panel to be on screen before asking the window manager for anything.
    static SETTLE: slint::Timer = slint::Timer::default();
}

fn with_x<T>(f: impl FnOnce(&X) -> Option<T>) -> Option<T> {
    XCONN.with(|c| {
        c.get_or_init(|| {
            let (conn, n) = x11rb::connect(None).map_err(|e| eprintln!("Watcher couldn't reach the X server: {e}")).ok()?;
            let root = conn.setup().roots.get(n)?.root;
            Some(X { conn, root })
        })
        .as_ref()
        .and_then(f)
    })
}

fn atom(x: &X, name: &str) -> Option<u32> {
    Some(x.conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom)
}

pub(super) fn system_attributes(a: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    use winit::platform::x11::{WindowAttributesExtX11, WindowType};
    a.with_x11_window_type(vec![WindowType::Utility]).with_name("watcher", "Watcher")
}

/// The display's scale, as winit reads it: WINIT_X11_SCALE_FACTOR, then Xft.dpi.
fn scale() -> f64 {
    if let Some(s) = std::env::var("WINIT_X11_SCALE_FACTOR").ok().and_then(|v| v.parse::<f64>().ok()) {
        if s > 0.0 {
            return s;
        }
    }
    with_x(|x| {
        let reply = x.conn.get_property(false, x.root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, 0, 1 << 16).ok()?.reply().ok()?;
        let text = String::from_utf8_lossy(&reply.value).into_owned();
        text.lines()
            .find_map(|l| l.strip_prefix("Xft.dpi:"))
            .and_then(|v| v.trim().parse::<f64>().ok())
            .map(|dpi| (dpi / 96.0).max(1.0))
    })
    .unwrap_or(1.0)
}

/// Where the pointer is, in physical pixels.
pub fn pointer() -> Option<(f64, f64)> {
    with_x(|x| {
        let p = x.conn.query_pointer(x.root).ok()?.reply().ok()?;
        Some((p.root_x as f64, p.root_y as f64))
    })
}

/// The work area of the screen holding `point`: the screen less the panels docked to its edges.
pub fn work_area(point: Option<(f64, f64)>) -> Screen {
    let scale = scale();
    with_x(|x| {
        let monitors = x.conn.randr_get_monitors(x.root, true).ok()?.reply().ok()?.monitors;
        let rects: Vec<(f64, f64, f64, f64, bool)> =
            monitors.iter().map(|m| (m.x as f64, m.y as f64, m.width as f64, m.height as f64, m.primary)).collect();
        let inside = point.and_then(|(px, py)| rects.iter().find(|r| px >= r.0 && px < r.0 + r.2 && py >= r.1 && py < r.1 + r.3));
        let m = *inside.or_else(|| rects.iter().find(|r| r.4)).or(rects.first())?;
        let mut area = (m.0, m.1, m.2, m.3);
        // One work area spans every screen, so cut it to this one.
        if let Some(wa) = atom(x, "_NET_WORKAREA") {
            if let Ok(Some(r)) = x.conn.get_property(false, x.root, wa, AtomEnum::CARDINAL, 0, 4).map(|c| c.reply().ok()) {
                let v: Vec<u32> = r.value32().map(|i| i.collect()).unwrap_or_default();
                if v.len() == 4 {
                    let (wx, wy, ww, wh) = (v[0] as f64, v[1] as f64, v[2] as f64, v[3] as f64);
                    let left = area.0.max(wx);
                    let top = area.1.max(wy);
                    let right = (area.0 + area.2).min(wx + ww);
                    let bottom = (area.1 + area.3).min(wy + wh);
                    if right - left > 200.0 && bottom - top > 200.0 {
                        area = (left, top, right - left, bottom - top);
                    }
                }
            }
        }
        Some(Screen { x: area.0, y: area.1, width: area.2, height: area.3, scale, taskbar_top: area.1 > m.1 })
    })
    .unwrap_or(Screen { scale, ..Default::default() })
}

fn xid(w: &slint::Window) -> Option<u32> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    super::with_window(w, |w| match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(h) => Some(h.window as u32),
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        _ => None,
    })
    .flatten()
}

/// Keeps the panel off the taskbar and the pager, above other windows, on every desktop, and
/// gives it the keyboard so a click anywhere else closes it.
///
/// The window manager ignores all of this until the window is on screen, and `show` returns
/// before it is. So this waits for the window to be mapped, then asks.
pub fn after_show(panel: &crate::Panel) {
    use slint::ComponentHandle;
    let weak = panel.as_weak();
    let tries = Cell::new(0u32);
    SETTLE.with(|t| {
        t.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(8), move || {
            tries.set(tries.get() + 1);
            let Some(p) = weak.upgrade() else { return SETTLE.with(|t| t.stop()) };
            let win = xid(p.window());
            if win.is_some_and(mapped) || tries.get() > 60 {
                SETTLE.with(|t| t.stop());
                // On screen now, so the slide-in is seen from its first frame.
                p.set_shown(true);
                let Some(win) = win else { return };
                if let Some((rx, ry, rw, rh)) = REGION.with(|r| r.get()) {
                    set_input_region(p.window(), rx, ry, rw, rh);
                }
                settle(win);
            }
        })
    });
}

fn mapped(win: u32) -> bool {
    with_x(|x| Some(x.conn.get_window_attributes(win).ok()?.reply().ok()?.map_state == xproto::MapState::VIEWABLE)).unwrap_or(false)
}

fn settle(win: u32) {
    with_x(|x| {
        let state = atom(x, "_NET_WM_STATE")?;
        let pairs = [("_NET_WM_STATE_SKIP_TASKBAR", "_NET_WM_STATE_SKIP_PAGER"), ("_NET_WM_STATE_ABOVE", "_NET_WM_STATE_STICKY")];
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        for (a, b) in pairs {
            let (a, b) = (atom(x, a)?, atom(x, b)?);
            // 1 adds the states; 1 at the end says a normal application asked.
            let event = ClientMessageEvent::new(32, win, state, [1, a, b, 1, 0]);
            let _ = x.conn.send_event(false, x.root, mask, event);
        }
        // Asked for as a pager would, the one kind of request focus-stealing prevention lets
        // through. The person just clicked the tray icon, so the panel is what they want.
        let active = atom(x, "_NET_ACTIVE_WINDOW")?;
        let event = ClientMessageEvent::new(32, win, active, [2, 0, 0, 0, 0]);
        let _ = x.conn.send_event(false, x.root, mask, event);
        let _ = x.conn.flush();
        Some(())
    });
}

/// Lets clicks through everywhere but the panel and its menu. The window is larger than the
/// panel so its shadow fits, and the shadow shouldn't block whatever is under it.
pub fn set_input_region(w: &slint::Window, x0: f32, y0: f32, width: f32, height: f32) {
    REGION.with(|r| r.set(Some((x0, y0, width, height))));
    let Some(win) = xid(w) else { return };
    let s = w.scale_factor();
    let rect = xproto::Rectangle {
        x: (x0 * s).floor().max(0.0) as i16,
        y: (y0 * s).floor().max(0.0) as i16,
        width: (width * s).ceil().max(1.0) as u16,
        height: (height * s).ceil().max(1.0) as u16,
    };
    with_x(|x| {
        x.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, xproto::ClipOrdering::UNSORTED, win, 0, 0, &[rect]).ok()?;
        x.conn.flush().ok()
    });
}

/// KDE's "Animation speed" at its slowest end, or GNOME's animations switch turned off.
pub fn reduce_motion() -> bool {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| dirs_home().map(|h| h.join(".config")));
    if let Some(text) = config.and_then(|c| std::fs::read_to_string(c.join("kdeglobals")).ok()) {
        let factor = text.lines().find_map(|l| l.trim().strip_prefix("AnimationDurationFactor=")).and_then(|v| v.trim().parse::<f64>().ok());
        if factor == Some(0.0) {
            return true;
        }
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    if desktop.contains("gnome") || desktop.contains("unity") || desktop.contains("cinnamon") {
        if let Ok(out) = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "enable-animations"]).output() {
            return String::from_utf8_lossy(&out.stdout).trim() == "false";
        }
    }
    false
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub(super) fn launch(url: &str) -> std::io::Result<()> {
    let mut child = std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

// MARK: One Watcher at a time

pub struct Instance(Option<UnixListener>);

/// The folder for the socket: only this user can open it.
fn runtime_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()) {
        return Some(d);
    }
    let uid = unsafe { libc::getuid() };
    let dir = std::env::temp_dir().join(format!("watcher-{uid}"));
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&dir);
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    // Someone else's folder, or one others can write to, isn't safe to listen in.
    (meta.is_dir() && meta.uid() == uid && meta.permissions().mode() & 0o077 == 0).then_some(dir)
}

/// None when Watcher is already running: it was asked to open its panel instead.
pub fn single_instance() -> Option<Instance> {
    let name = if std::env::args().any(|a| a == "--sample") { "watcher-sample.sock" } else { "watcher.sock" };
    let Some(path) = runtime_dir().map(|d| d.join(name)) else { return Some(Instance(None)) };
    if let Ok(mut s) = UnixStream::connect(&path) {
        let _ = s.write_all(b"open\n");
        return None;
    }
    // A socket left by a Watcher that crashed.
    let _ = std::fs::remove_file(&path);
    match UnixListener::bind(&path) {
        Ok(l) => Some(Instance(Some(l))),
        Err(e) => {
            eprintln!("Watcher couldn't listen for a second launch: {e}");
            Some(Instance(None))
        }
    }
}

impl Instance {
    pub fn listen(self, on_open: impl Fn() + Send + 'static) {
        let Some(listener) = self.0 else { return };
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 8];
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                if stream.read(&mut buf).is_ok_and(|n| buf[..n].starts_with(b"open")) {
                    on_open();
                }
            }
        });
    }
}
