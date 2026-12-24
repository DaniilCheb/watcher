//! The panel above or below the tray icon. A port of `MenuBarController.swift`.
//!
//! The window is a little larger than the panel, so the panel's shadow can be drawn by the page.

use serde::Serialize;
use std::sync::Mutex;
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

/// The panel's width, as on macOS.
const WIDTH: f64 = 340.0;
/// Room around the panel for its shadow, in points. Matches `--margin` in style.css.
const MARGIN: f64 = 16.0;
/// The gap between the panel and the screen edge or taskbar.
const GAP: f64 = 8.0;

#[derive(Default)]
pub struct PanelState(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    open: bool,
    placed: bool,
    focused: bool,
    closed_at: Option<Instant>,
    /// Where the tray icon is, in physical pixels: its right edge and its middle.
    anchor: Option<(f64, f64)>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Opening {
    /// The tallest the panel may be, in points.
    max_height: f64,
    /// Which side the taskbar is on, so the panel slides in from it.
    edge: &'static str,
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("panel")
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let window = WebviewWindowBuilder::new(app, "panel", WebviewUrl::App("index.html".into()))
        .title("Watcher")
        .inner_size(WIDTH + 2.0 * MARGIN, 160.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .visible(false)
        .build()?;
    let app = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Focused(true) => app.state::<PanelState>().0.lock().unwrap().focused = true,
        // Only after it had focus: some window managers report a loss before the first focus arrives.
        WindowEvent::Focused(false) => {
            if app.state::<PanelState>().0.lock().unwrap().focused {
                close(&app);
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            close(&app);
        }
        _ => {}
    });
    Ok(())
}

/// Opens the panel, or closes it if it's open. `anchor` is the tray icon's right edge and middle.
pub fn toggle(app: &AppHandle, anchor: Option<(f64, f64)>) {
    let state = app.state::<PanelState>();
    let inner = state.0.lock().unwrap();
    if inner.open {
        drop(inner);
        return close(app);
    }
    // The click that closes the panel from outside can be the same one that lands here.
    if inner.closed_at.is_some_and(|t| t.elapsed().as_secs_f64() < 0.2) {
        return;
    }
    drop(inner);
    open(app, anchor);
}

fn open(app: &AppHandle, anchor: Option<(f64, f64)>) {
    let Some(window) = window(app) else { return };
    let anchor = anchor.or_else(|| corner(app));
    {
        let state = app.state::<PanelState>();
        let mut inner = state.0.lock().unwrap();
        inner.open = true;
        inner.placed = false;
        inner.focused = false;
        inner.anchor = anchor;
    }
    let (max_height, edge) = match monitor(app, anchor) {
        Some(m) => {
            let area = m.work_area();
            let s = m.scale_factor();
            let bottom = anchor.is_some_and(|(_, y)| y > area.position.y as f64 + area.size.height as f64 / 2.0);
            (area.size.height as f64 / s - 24.0, if bottom { "bottom" } else { "top" })
        }
        None => (800.0, "bottom"),
    };
    let _ = window.emit("open", Opening { max_height, edge });
    // Read the apps again for the freshest list, without holding up the panel.
    let app = app.clone();
    std::thread::spawn(move || crate::refresh(&app));
}

pub fn close(app: &AppHandle) {
    {
        let state = app.state::<PanelState>();
        let mut inner = state.0.lock().unwrap();
        if !inner.open {
            return;
        }
        inner.open = false;
        inner.focused = false;
        inner.closed_at = Some(Instant::now());
    }
    if let Some(window) = window(app) {
        let _ = window.hide();
        let _ = window.emit("closed", ());
    }
}

/// Where the panel goes without a tray click to go by (a second launch, Open Watcher in the menu):
/// the right end of the taskbar on the screen with the pointer. The taskbar's side is where the
/// work area stops short of the screen.
fn corner(app: &AppHandle) -> Option<(f64, f64)> {
    let pointer = app.cursor_position().ok().map(|p| (p.x, p.y));
    let m = monitor(app, pointer)?;
    let area = m.work_area();
    let (top, height) = (area.position.y as f64, area.size.height as f64);
    let right = (area.position.x + area.size.width as i32) as f64 - GAP * m.scale_factor();
    let taskbar_on_top = area.position.y > m.position().y;
    Some((right, if taskbar_on_top { top + 1.0 } else { top + height - 1.0 }))
}

fn monitor(app: &AppHandle, anchor: Option<(f64, f64)>) -> Option<tauri::Monitor> {
    let monitors = app.available_monitors().ok()?;
    let inside = anchor.and_then(|(x, y)| {
        monitors.iter().find(|m| {
            let (p, s) = (m.position(), m.size());
            x >= p.x as f64 && x < p.x as f64 + s.width as f64 && y >= p.y as f64 && y < p.y as f64 + s.height as f64
        })
    });
    inside.cloned().or_else(|| app.primary_monitor().ok().flatten()).or_else(|| monitors.into_iter().next())
}

/// Sizes the panel to its list and keeps it against the taskbar while the list changes height.
pub fn fit(app: &AppHandle, height: f64) {
    let Some(window) = window(app) else { return };
    let (anchor, first) = {
        let state = app.state::<PanelState>();
        let mut inner = state.0.lock().unwrap();
        if !inner.open {
            return;
        }
        let first = !inner.placed;
        inner.placed = true;
        (inner.anchor, first)
    };
    let Some(m) = monitor(app, anchor) else { return };
    let s = m.scale_factor();
    let area = m.work_area();
    let (left, top) = (area.position.x as f64, area.position.y as f64);
    let (right, bottom) = (left + area.size.width as f64, top + area.size.height as f64);
    let width = ((WIDTH + 2.0 * MARGIN) * s).round();
    let height = ((height + 2.0 * MARGIN) * s).round();
    let margin = MARGIN * s;
    let gap = GAP * s;

    // Line up the panel's right edge with the icon, then keep it on screen.
    let icon_right = anchor.map_or(right - gap, |(x, _)| x);
    let panel_left = (icon_right - WIDTH * s).min(right - gap - WIDTH * s).max(left + gap);
    let below_middle = anchor.is_none_or(|(_, y)| y > top + (bottom - top) / 2.0);
    let y = if below_middle { bottom - gap + margin - height } else { top + gap - margin };

    let _ = window.set_size(PhysicalSize::new(width as u32, height as u32));
    let _ = window.set_position(PhysicalPosition::new((panel_left - margin).round() as i32, y.round() as i32));
    if first {
        let _ = window.show();
        let _ = window.set_always_on_top(true);
        let _ = window.set_focus();
        let _ = window.emit("shown", ());
    }
}
