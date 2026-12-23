//! The tray icon: the menu bar pill's stand-in on Linux and Windows.
//!
//! Linux uses StatusNotifierItem through ksni, which KDE, GNOME (with the AppIndicator extension),
//! Cinnamon, XFCE and most bars show. Windows uses the notification area.

use crate::icon::{self, Status};

const SIZES: [u32; 2] = [32, 64];

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::StandardItem;
    use ksni::{Icon, MenuItem, ToolTip};

    struct Item {
        status: Status,
    }

    impl ksni::Tray for Item {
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
            crate::tray_clicked(((x, y) != (0, 0)).then_some((x as f64, y as f64)));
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
                    activate: Box::new(|_: &mut Self| crate::tray_clicked(None)),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Quit Watcher".into(),
                    activate: Box::new(|_: &mut Self| {
                        let _ = slint::invoke_from_event_loop(crate::quit);
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    pub struct Tray {
        handle: Option<Handle<Item>>,
        last: Status,
    }

    impl Tray {
        pub fn new() -> Self {
            let handle = match (Item { status: Status::default() }).spawn() {
                Ok(h) => Some(h),
                Err(e) => {
                    // No tray host (plain GNOME without the extension). Launching Watcher again still opens it.
                    eprintln!("Watcher couldn't add its tray icon: {e}");
                    None
                }
            };
            Tray { handle, last: Status::default() }
        }

        pub fn update(&mut self, status: Status) {
            if status == self.last {
                return;
            }
            self.last = status.clone();
            if let Some(h) = &self.handle {
                h.update(move |t| t.status = status);
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub struct Tray {
        icon: Option<TrayIcon>,
        last: Status,
    }

    fn image(status: &Status) -> Option<tray_icon::Icon> {
        tray_icon::Icon::from_rgba(icon::render(status, SIZES[0]), SIZES[0], SIZES[0]).ok()
    }

    impl Tray {
        pub fn new() -> Self {
            let menu = Menu::new();
            let open = MenuItem::with_id("open", "Open Watcher", true, None);
            let quit = MenuItem::with_id("quit", "Quit Watcher", true, None);
            let _ = menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit]);
            MenuEvent::set_event_handler(Some(|e: MenuEvent| match e.id.0.as_str() {
                "open" => crate::tray_clicked(None),
                "quit" => {
                    let _ = slint::invoke_from_event_loop(crate::quit);
                }
                _ => {}
            }));
            TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
                if let TrayIconEvent::Click { rect, button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    let (x, y) = (rect.position.x + rect.size.width as f64, rect.position.y + rect.size.height as f64 / 2.0);
                    crate::tray_clicked(Some((x, y)));
                }
            }));
            let status = Status::default();
            let mut builder = TrayIconBuilder::new().with_tooltip("Watcher").with_menu(Box::new(menu)).with_menu_on_left_click(false);
            if let Some(i) = image(&status) {
                builder = builder.with_icon(i);
            }
            let icon = match builder.build() {
                Ok(i) => Some(i),
                Err(e) => {
                    eprintln!("Watcher couldn't add its tray icon: {e}");
                    None
                }
            };
            Tray { icon, last: status }
        }

        pub fn update(&mut self, status: Status) {
            if status == self.last {
                return;
            }
            if let Some(t) = &self.icon {
                let _ = t.set_icon(image(&status));
                let tip = if status.summary.is_empty() { "Watcher".to_string() } else { status.summary.clone() };
                let _ = t.set_tooltip(Some(tip));
            }
            self.last = status;
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::*;
    pub struct Tray;
    impl Tray {
        pub fn new() -> Self {
            Tray
        }
        pub fn update(&mut self, _: Status) {}
    }
}

pub use imp::Tray;
