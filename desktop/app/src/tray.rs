//! The tray icon: the menu bar pill's stand-in on Linux and Windows.
//!
//! Linux uses StatusNotifierItem through ksni, which KDE, GNOME (with the AppIndicator extension),
//! Cinnamon, XFCE and most bars show. Windows uses Tauri's own tray icon.

use crate::icon::{self, Status};
use tauri::AppHandle;

const SIZES: [u32; 2] = [32, 64];

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::StandardItem;
    use ksni::{Icon, MenuItem, ToolTip};
    use std::sync::Mutex;
    use tauri::Manager;

    pub struct Tray {
        app: AppHandle,
        status: Status,
    }

    pub struct TrayHandle(Mutex<Option<Handle<Tray>>>);

    impl ksni::Tray for Tray {
        // Left click opens the panel straight away instead of a menu.
        const MENU_ON_ACTIVATE: bool = false;

        fn id(&self) -> String {
            "watcher".into()
        }

        fn title(&self) -> String {
            "Watcher".into()
        }

        fn activate(&mut self, x: i32, y: i32) {
            // KDE sends where the click was. Some hosts send 0, 0: then the pointer is the best guess.
            let anchor = ((x, y) != (0, 0))
                .then_some((x as f64, y as f64))
                .or_else(|| self.app.cursor_position().ok().map(|p| (p.x, p.y)).filter(|p| *p != (0.0, 0.0)));
            let app = self.app.clone();
            let _ = self.app.run_on_main_thread(move || crate::panel::toggle(&app, anchor));
        }

        fn icon_pixmap(&self) -> Vec<Icon> {
            SIZES
                .iter()
                .map(|&size| {
                    let mut data = icon::render(&self.status, size);
                    // RGBA to ARGB.
                    for p in data.chunks_exact_mut(4) {
                        p.rotate_right(1);
                    }
                    Icon { width: size as i32, height: size as i32, data }
                })
                .collect()
        }

        fn tool_tip(&self) -> ToolTip {
            ToolTip { title: "Watcher".into(), description: self.status.summary.clone(), ..Default::default() }
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "Open Watcher".into(),
                    activate: Box::new(|t: &mut Self| {
                        let app = t.app.clone();
                        let _ = t.app.run_on_main_thread(move || crate::panel::toggle(&app, None));
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Quit Watcher".into(),
                    activate: Box::new(|t: &mut Self| t.app.exit(0)),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    pub fn create(app: &AppHandle) -> tauri::Result<()> {
        let tray = Tray { app: app.clone(), status: Status::default() };
        let handle = match tray.spawn() {
            Ok(handle) => Some(handle),
            Err(e) => {
                // No tray host (plain GNOME without the extension). Launching Watcher again still opens it.
                eprintln!("Watcher couldn't add its tray icon: {e}");
                None
            }
        };
        app.manage(TrayHandle(Mutex::new(handle)));
        Ok(())
    }

    pub fn update(app: &AppHandle, status: Status) {
        let Some(state) = app.try_state::<TrayHandle>() else { return };
        let guard = state.0.lock().unwrap();
        if let Some(handle) = guard.as_ref() {
            handle.update(|t| {
                if t.status != status {
                    t.status = status;
                }
            });
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::Mutex;
    use tauri::image::Image;
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use tauri::Manager;

    pub struct TrayHandle(TrayIcon, Mutex<Status>);

    fn image(status: &Status) -> Image<'static> {
        Image::new_owned(icon::render(status, SIZES[0]), SIZES[0], SIZES[0])
    }

    pub fn create(app: &AppHandle) -> tauri::Result<()> {
        let open = MenuItemBuilder::with_id("open", "Open Watcher").build(app)?;
        let quit = MenuItemBuilder::with_id("quit", "Quit Watcher").build(app)?;
        let menu = MenuBuilder::new(app).item(&open).separator().item(&quit).build()?;
        let status = Status::default();
        let tray = TrayIconBuilder::with_id("watcher")
            .icon(image(&status))
            .tooltip("Watcher")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id().as_ref() {
                "open" => crate::panel::toggle(app, None),
                "quit" => app.exit(0),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click { rect, button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    let p = rect.position.to_physical::<f64>(1.0);
                    let s = rect.size.to_physical::<f64>(1.0);
                    crate::panel::toggle(tray.app_handle(), Some((p.x + s.width, p.y + s.height / 2.0)));
                }
            })
            .build(app)?;
        app.manage(TrayHandle(tray, Mutex::new(status)));
        Ok(())
    }

    pub fn update(app: &AppHandle, status: Status) {
        let Some(state) = app.try_state::<TrayHandle>() else { return };
        let mut last = state.1.lock().unwrap();
        if *last == status {
            return;
        }
        let _ = state.0.set_icon(Some(image(&status)));
        let _ = state.0.set_tooltip(Some(if status.summary.is_empty() { "Watcher".into() } else { status.summary.clone() }));
        *last = status;
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::*;
    pub fn create(_: &AppHandle) -> tauri::Result<()> {
        Ok(())
    }
    pub fn update(_: &AppHandle, _: Status) {}
}

pub use imp::{create, update};
