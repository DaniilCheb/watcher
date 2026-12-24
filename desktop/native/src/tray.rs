//! The tray icon: the menu bar pill's stand-in on Linux and Windows.
//!
//! Linux uses StatusNotifierItem through ksni, which KDE, GNOME (with the AppIndicator extension),
//! Cinnamon, XFCE and most bars show. Windows uses the notification area.

use crate::icon::{self, Frame, Status};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SIZES: [u32; 2] = [32, 64];

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::StandardItem;
    use ksni::{Icon, MenuItem, ToolTip};

    struct Item {
        icons: Vec<Icon>,
        summary: String,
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
            self.icons.clone()
        }

        fn tool_tip(&self) -> ToolTip {
            ToolTip { title: "Watcher".into(), description: self.summary.clone(), ..Default::default() }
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

    fn icons(draw: &dyn Fn(u32) -> Vec<u8>) -> Vec<Icon> {
        SIZES
            .iter()
            .map(|&size| {
                let mut data = draw(size);
                // RGBA to ARGB.
                for p in data.chunks_exact_mut(4) {
                    p.rotate_right(1);
                }
                Icon { width: size as i32, height: size as i32, data }
            })
            .collect()
    }

    pub struct Host {
        handle: Option<Handle<Item>>,
    }

    impl Host {
        pub fn new() -> Self {
            let first = Item { icons: icons(&|size| icon::render(&Status::default(), size)), summary: String::new() };
            let handle = match first.spawn() {
                Ok(h) => Some(h),
                Err(e) => {
                    // No tray host (plain GNOME without the extension). Launching Watcher again still opens it.
                    eprintln!("Watcher couldn't add its tray icon: {e}");
                    None
                }
            };
            Host { handle }
        }

        /// Shows a new picture, and the tooltip when it's given.
        pub fn show(&mut self, draw: &dyn Fn(u32) -> Vec<u8>, summary: Option<&str>) {
            let Some(h) = &self.handle else { return };
            let icons = icons(draw);
            let summary = summary.map(str::to_string);
            h.update(move |t| {
                t.icons = icons;
                if let Some(s) = summary {
                    t.summary = s;
                }
            });
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub struct Host {
        icon: Option<TrayIcon>,
    }

    fn image(rgba: Vec<u8>) -> Option<tray_icon::Icon> {
        tray_icon::Icon::from_rgba(rgba, SIZES[0], SIZES[0]).ok()
    }

    impl Host {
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
            let mut builder = TrayIconBuilder::new().with_tooltip("Watcher").with_menu(Box::new(menu)).with_menu_on_left_click(false);
            if let Some(i) = image(icon::render(&Status::default(), SIZES[0])) {
                builder = builder.with_icon(i);
            }
            let icon = match builder.build() {
                Ok(i) => Some(i),
                Err(e) => {
                    eprintln!("Watcher couldn't add its tray icon: {e}");
                    None
                }
            };
            Host { icon }
        }

        /// Shows a new picture, and the tooltip when it's given.
        pub fn show(&mut self, draw: &dyn Fn(u32) -> Vec<u8>, summary: Option<&str>) {
            let Some(t) = &self.icon else { return };
            let _ = t.set_icon(image(draw(SIZES[0])));
            if let Some(s) = summary {
                let tip = if s.is_empty() { "Watcher" } else { s };
                let _ = t.set_tooltip(Some(tip));
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::*;
    pub struct Host;
    impl Host {
        pub fn new() -> Self {
            Host
        }
        pub fn show(&mut self, _: &dyn Fn(u32) -> Vec<u8>, _: Option<&str>) {}
    }
}

/// How long a change of status takes to play.
const CHANGE: Duration = Duration::from_millis(420);
/// One turn of the running arc.
const TURN: Duration = Duration::from_millis(1100);
/// One breath of the needs-you lamp.
const BREATH: Duration = Duration::from_millis(2200);

struct State {
    host: imp::Host,
    status: Status,
    prev: Option<Status>,
    changed: Instant,
    born: Instant,
    reduce: bool,
}

impl State {
    fn frame(&self, now: Instant) -> Frame {
        let t = now.duration_since(self.born).as_secs_f32();
        Frame {
            spin: t / TURN.as_secs_f32(),
            glow: 0.5 - 0.5 * (t / BREATH.as_secs_f32() * std::f32::consts::TAU).cos(),
            change: (now.duration_since(self.changed).as_secs_f32() / CHANGE.as_secs_f32()).min(1.0),
        }
    }

    /// How soon the next frame is needed, or None when the icon is at rest.
    fn next(&self, now: Instant) -> Option<Duration> {
        if self.reduce {
            return None;
        }
        let changing = self.prev.is_some() && now.duration_since(self.changed) < CHANGE;
        if changing {
            return Some(Duration::from_millis(33));
        }
        if self.status.needs_you > 0 {
            Some(Duration::from_millis(90))
        } else if self.status.ready == 0 && self.status.running > 0 {
            Some(Duration::from_millis(66))
        } else {
            None
        }
    }

    fn draw(&mut self, now: Instant, summary: Option<&str>) {
        let f = if self.reduce { Frame::STILL } else { self.frame(now) };
        if f.change >= 1.0 {
            self.prev = None;
        }
        let (status, prev) = (&self.status, self.prev.as_ref());
        self.host.show(&|size| icon::render_frame(status, prev, size, f), summary);
    }
}

/// The tray icon, animated: the running arc turns, the needs-you lamp breathes, and a change of
/// status rolls in. It only draws while something moves, and not at all with reduced motion.
pub struct Tray {
    state: Rc<RefCell<State>>,
    timer: Rc<slint::Timer>,
}

impl Tray {
    pub fn new() -> Self {
        let now = Instant::now();
        let state = State { host: imp::Host::new(), status: Status::default(), prev: None, changed: now, born: now, reduce: false };
        Tray { state: Rc::new(RefCell::new(state)), timer: Rc::new(slint::Timer::default()) }
    }

    pub fn set_reduce_motion(&mut self, reduce: bool) {
        self.state.borrow_mut().reduce = reduce;
    }

    pub fn update(&mut self, status: Status) {
        let now = Instant::now();
        {
            let mut s = self.state.borrow_mut();
            if status == s.status {
                return;
            }
            let summary_changed = status.summary != s.status.summary;
            let looks_different = status.needs_you != s.status.needs_you
                || status.ready != s.status.ready
                || status.running != s.status.running
                || status.warning != s.status.warning;
            let old = std::mem::replace(&mut s.status, status);
            if looks_different && !s.reduce {
                // Plays from the last status to this one.
                s.prev = Some(old);
                s.changed = now;
            }
            let summary = summary_changed.then(|| s.status.summary.clone());
            s.draw(now, summary.as_deref());
        }
        self.schedule();
    }

    /// Keeps frames coming while something moves.
    fn schedule(&self) {
        let Some(wait) = self.state.borrow().next(Instant::now()) else {
            self.timer.stop();
            return;
        };
        let (state, timer) = (Rc::downgrade(&self.state), Rc::downgrade(&self.timer));
        self.timer.start(slint::TimerMode::Repeated, wait, move || {
            let (Some(state), Some(timer)) = (state.upgrade(), timer.upgrade()) else { return };
            let now = Instant::now();
            let next = {
                let mut s = state.borrow_mut();
                s.draw(now, None);
                s.next(now)
            };
            match next {
                None => timer.stop(),
                Some(d) if d != timer.interval() => timer.set_interval(d),
                _ => {}
            }
        });
    }
}
