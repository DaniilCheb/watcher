//! Windows, through Win32.

use super::Screen;
use slint::winit_030::winit;
use std::cell::Cell;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, GetMonitorInfoW, MonitorFromPoint, SetWindowRgn, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SW_SHOWNORMAL};

thread_local! {
    static REGION: Cell<Option<(f32, f32, f32, f32)>> = const { Cell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(super) fn system_attributes(a: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows;
    a.with_skip_taskbar(true)
}

pub fn pointer() -> Option<(f64, f64)> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x as f64, p.y as f64))
}

/// The work area of the screen holding `point`: the screen less the taskbar.
pub fn work_area(point: Option<(f64, f64)>) -> Screen {
    let (x, y) = point.unwrap_or((0.0, 0.0));
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: x as i32, y: y as i32 }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Screen::default();
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let scale = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 { dx as f64 / 96.0 } else { 1.0 };
        let w: RECT = info.rcWork;
        Screen {
            x: w.left as f64,
            y: w.top as f64,
            width: (w.right - w.left) as f64,
            height: (w.bottom - w.top) as f64,
            scale,
            taskbar_top: w.top > info.rcMonitor.top,
        }
    }
}

fn hwnd(w: &slint::Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    super::with_window(w, |w| match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    })
    .flatten()
}

pub fn after_show(w: &slint::Window) {
    if let Some((x, y, width, height)) = REGION.with(|r| r.get()) {
        set_input_region(w, x, y, width, height);
    }
    let _ = super::with_window(w, |w| w.focus_window());
}

/// Lets clicks through everywhere but the panel and its menu.
pub fn set_input_region(w: &slint::Window, x: f32, y: f32, width: f32, height: f32) {
    REGION.with(|r| r.set(Some((x, y, width, height))));
    let Some(h) = hwnd(w) else { return };
    let s = w.scale_factor();
    unsafe {
        let rgn = CreateRectRgn((x * s) as i32, (y * s) as i32, ((x + width) * s).ceil() as i32, ((y + height) * s).ceil() as i32);
        // The window owns the region from here on.
        SetWindowRgn(h, rgn, 1);
    }
}

/// "Show animations in Windows" turned off.
pub fn reduce_motion() -> bool {
    let mut on: i32 = 1;
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as *mut _, 0) };
    ok != 0 && on == 0
}

pub(super) fn launch(url: &str) -> std::io::Result<()> {
    let (verb, file) = (wide("open"), wide(url));
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    if r as isize <= 32 {
        return Err(std::io::Error::other(format!("ShellExecute returned {}", r as isize)));
    }
    Ok(())
}

// MARK: One Watcher at a time

pub struct Instance(isize);

/// None when Watcher is already running: it was asked to open its panel instead.
pub fn single_instance() -> Option<Instance> {
    let name = if std::env::args().any(|a| a == "--sample") { "Local\\WatcherSampleOpen" } else { "Local\\WatcherOpen" };
    let name = wide(name);
    unsafe {
        let event = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
        if event.is_null() {
            return Some(Instance(0));
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            SetEvent(event);
            CloseHandle(event);
            return None;
        }
        Some(Instance(event as isize))
    }
}

impl Instance {
    pub fn listen(self, on_open: impl Fn() + Send + 'static) {
        if self.0 == 0 {
            return;
        }
        let event = self.0;
        std::thread::spawn(move || loop {
            if unsafe { WaitForSingleObject(event as _, INFINITE) } != 0 {
                return;
            }
            on_open();
        });
    }
}
