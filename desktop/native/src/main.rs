//! Watcher for Linux and Windows: a native panel drawn by Slint, with no browser engine inside.
//!
//! The UI thread owns the list and the window. A worker thread reads the agents' files whenever
//! they change on disk (and every two seconds for the things files can't tell it), then hands a
//! snapshot back to the UI thread, which updates only the rows that changed.

// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod format;
mod icon;
mod platform;
mod signin;
mod sound;
mod tray;
mod worker;

slint::include_modules!();

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use watcher_core::detect::LocalModel;
use watcher_core::*;
use watcher_core::App as Agent;

/// The panel's width, as on macOS.
pub const WIDTH: f64 = 340.0;
/// Room around the panel for its shadow, in logical pixels. Matches `margin` in panel.slint.
pub const MARGIN: f64 = 16.0;
/// The gap between the panel and the screen edge or taskbar.
pub const GAP: f64 = 8.0;
/// How many reviews show before "Show earlier reviews".
const FIRST_REVIEWS: usize = 12;
/// How long a Done row stays before the list closes the gap: the tick, then most of the dust.
const FINISH_TIME: Duration = Duration::from_millis(90 + 360);
/// New running sessions arrive one at a time, this far apart.
const ARRIVAL_INTERVAL: Duration = Duration::from_millis(420);
/// A row that leaves fades and folds for this long before it's dropped. Matches Theme.move.
const LEAVE_TIME: Duration = Duration::from_millis(280);
/// The panel's closing fade, before the window goes.
const CLOSE_TIME: Duration = Duration::from_millis(150);
/// After opening, the panel holds still this long before anything grows in.
const SETTLE_TIME: Duration = Duration::from_millis(350);

/// What Watcher last heard from an account. Shown under "Accounts" in Tracking.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum AccountState {
    #[default]
    Unknown,
    Live,
    Expired,
    SignedOut,
    Unavailable,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(default = "yes")]
    play_completion_sound: bool,
    #[serde(default)]
    tracking: Tracking,
    /// Accounts and model servers linked in Tracking.
    #[serde(default)]
    linked: Vec<accounts::Linked>,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings { play_completion_sound: true, tracking: Tracking::default(), linked: vec![] }
    }
}

fn settings_file() -> PathBuf {
    Paths::data_dir().join("settings.json")
}

impl Settings {
    fn load() -> Self {
        std::fs::read(settings_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let saved = std::fs::create_dir_all(Paths::data_dir())
            .and_then(|_| watcher_core::util::write_atomic(&settings_file(), &serde_json::to_vec(self).unwrap_or_default()));
        if let Err(e) = saved {
            eprintln!("Watcher couldn't save settings: {e}");
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Needs,
    Ready,
}

/// A row playing the Done animation. It stays where it was until the dust settles.
struct Finishing {
    row: Row,
    group: Group,
}

struct App {
    panel: Panel,
    list: SessionList,
    settings: Settings,
    /// Every model seen lately and where, and the models loaded in local runners.
    seen: BTreeMap<String, String>,
    local: Vec<LocalModel>,
    finishing: Vec<Finishing>,
    /// Running sessions held back so a batch arrives one at a time.
    pending: HashSet<String>,
    /// Rows that should fade in when they first appear.
    arriving: HashSet<String>,
    /// Keys in the last list while the panel was open, for spotting arrivals.
    known: Option<HashSet<String>>,
    arrival_timers: Vec<slint::Timer>,
    review_count: usize,
    needs: Rc<VecModel<RowData>>,
    ready: Rc<VecModel<RowData>>,
    running: Rc<VecModel<RowData>>,
    /// Rows folding away in each group, and since when.
    leaving: [HashMap<SharedString, Instant>; 3],
    leave_timer: bool,
    gauges: Rc<VecModel<GaugeRow>>,
    /// Tracking: services on this computer, the ones that aren't, and linked accounts.
    sources: Rc<VecModel<SwitchData>>,
    missing: Rc<VecModel<SwitchData>>,
    linked: Rc<VecModel<SwitchData>>,
    accounts: accounts::Accounts,
    home: PathBuf,
    /// Counts each open and close, so a late timer from an earlier one does nothing.
    generation: u64,
    worker: Option<worker::Handle>,
    tray: tray::Tray,
    open: bool,
    focused: bool,
    closed_at: Option<Instant>,
    sample: bool,
    measure: format::Measure,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app, on the UI thread. Does nothing before start-up or after quitting.
fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut app) => app.as_mut().map(f),
        // Called back from inside an update: nothing to do twice.
        Err(_) => None,
    })
}

/// Runs `f` with the app from any thread.
fn post(f: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        with_app(f);
    });
}

impl App {
    fn reduce_motion(&self) -> bool {
        self.panel.global::<Theme>().get_reduce()
    }

    /// Takes a snapshot from the worker: updates the list, plays the sound, redraws.
    fn apply(&mut self, mut snapshot: SessionSnapshot) {
        self.seen = std::mem::take(&mut snapshot.models);
        self.local = std::mem::take(&mut snapshot.local_models);
        let finished = self.list.update(snapshot, now());
        if finished && self.settings.play_completion_sound {
            sound::play();
        }
        self.note_arrivals();
        self.render();
    }

    /// Holds back all but the oldest new running session, then shows the rest 420ms apart.
    fn note_arrivals(&mut self) {
        let model = self.list.model();
        let keys: HashSet<String> =
            model.needs_you.iter().chain(&model.ready).chain(&model.running).map(|r| r.id.token()).collect();
        if !self.open {
            self.known = None;
            return;
        }
        if let Some(known) = &self.known {
            if !self.reduce_motion() {
                for r in model.needs_you.iter().chain(&model.ready) {
                    if !known.contains(&r.id.token()) {
                        self.arriving.insert(r.id.token());
                    }
                }
                let mut fresh: Vec<&Row> = model.running.iter().filter(|r| !known.contains(&r.id.token())).collect();
                if !fresh.is_empty() {
                    fresh.sort_by(|a, b| a.since.total_cmp(&b.since));
                    self.arrival_timers.clear();
                    self.pending = fresh.iter().skip(1).map(|r| r.id.token()).collect();
                    for r in &fresh {
                        self.arriving.insert(r.id.token());
                    }
                    // A large batch waits at most two intervals.
                    let later: Vec<String> = fresh.iter().skip(1).take(2).map(|r| r.id.token()).collect();
                    for (index, key) in later.into_iter().enumerate() {
                        let timer = slint::Timer::default();
                        timer.start(slint::TimerMode::SingleShot, ARRIVAL_INTERVAL * (index as u32 + 1), move || {
                            with_app(|app| {
                                if index == 0 {
                                    app.pending.remove(&key);
                                } else {
                                    app.pending.clear();
                                }
                                app.render();
                            });
                        });
                        self.arrival_timers.push(timer);
                    }
                }
            }
        }
        self.known = Some(keys);
    }

    fn row_data(&mut self, row: &Row, quiet: bool, finishing: bool, now: f64) -> RowData {
        let key = row.id.token();
        let detail = format::detail(row);
        let source = row.source();
        let can_done = !quiet && row.can_be_done();
        let branch = row.branch.as_deref().map(|b| self.measure.fit_branch(b, &source, can_done)).unwrap_or_default();
        let label = [Some(row.title.clone()), detail.clone(), Some(source.clone()), row.branch.as_ref().map(|b| format!("branch {b}"))]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        RowData {
            arrive: self.arriving.remove(&key),
            key: key.into(),
            title: row.title.clone().into(),
            detail: detail.unwrap_or_default().into(),
            source: source.into(),
            branch: branch.into(),
            age: format::short_duration(now - row.since).into(),
            can_done,
            can_open: can_open(row),
            finishing,
            leaving: false,
            gap: false,
            label: label.into(),
        }
    }

    /// Redraws everything from the current list, keeping the rows that didn't change.
    fn render(&mut self) {
        let now = now();
        let model = self.list.model().clone();
        let mut needs: Vec<Row> = model.needs_you.clone();
        let mut ready: Vec<Row> = model.ready.clone();
        // Rows playing the Done animation stay in place until it ends.
        for f in &self.finishing {
            let list = if f.group == Group::Needs { &mut needs } else { &mut ready };
            if !list.iter().any(|r| r.id == f.row.id) {
                list.push(f.row.clone());
                list.sort_by(|a, b| b.since.total_cmp(&a.since));
            }
        }
        let finishing: HashSet<String> = self.finishing.iter().map(|f| f.row.id.token()).collect();
        let running: Vec<Row> = model.running.iter().filter(|r| !self.pending.contains(&r.id.token())).cloned().collect();

        let more = ready.len().saturating_sub(self.review_count);
        ready.truncate(self.review_count);

        let rows = |app: &mut App, list: &[Row], quiet: bool| -> Vec<RowData> {
            list.iter().map(|r| app.row_data(r, quiet, finishing.contains(&r.id.token()), now)).collect()
        };
        let needs = rows(self, &needs, false);
        let ready = rows(self, &ready, false);
        let running = rows(self, &running, true);
        // Rows fold away only where someone can see them.
        let animate = self.open && !self.reduce_motion();
        let [l0, l1, l2] = &mut self.leaving;
        let (n, r, u) = (sync(&self.needs, needs, l0, animate), sync(&self.ready, ready, l1, animate), sync(&self.running, running, l2, animate));
        if (n.1 || r.1 || u.1) && !self.leave_timer {
            self.leave_timer = true;
            slint::Timer::single_shot(LEAVE_TIME + Duration::from_millis(20), || {
                with_app(|app| {
                    app.leave_timer = false;
                    app.render();
                });
            });
        }

        let p = &self.panel;
        p.set_needs_live(n.0);
        p.set_ready_live(r.0);
        p.set_running_live(u.0);
        p.set_more_count(more as i32);
        p.set_spinning(model.running_count() > 0);
        let notices: Vec<&str> = self.list.notices().iter().map(|w| w.message()).collect();
        p.set_notice(notices.join("\n").into());
        p.set_notice_warning(self.list.has_warning());
        p.set_undoable(self.list.undoable(now).is_some());
        p.set_sound(self.settings.play_completion_sound);

        let usage = self.list.usage().view();
        let tracking = &self.settings.tracking;
        let mut gauges = Vec::new();
        if let Some(c) = usage.codex.as_ref().filter(|_| tracking.tracks_app(Agent::Codex)) {
            gauges.push(format::gauge("Codex", c, false));
        }
        if let Some(c) = usage.claude.as_ref().filter(|_| tracking.tracks_app(Agent::Claude)) {
            gauges.push(format::gauge("Claude", c, c.left.is_none()));
        }
        gauges.extend(self.linked_gauges(now));
        // Two to a line. Kept by name, so a dial that stays sweeps to its new value.
        // Antigravity's two dials (Gemini, Claude + GPT) always share a line.
        let mut lines: Vec<Vec<GaugeData>> = Vec::new();
        for (i, g) in gauges.iter().enumerate() {
            let ag = |g: &GaugeData| g.title.starts_with(accounts::AG);
            let open = lines.last().filter(|l| l.len() == 1);
            let split_pair = open.is_some_and(|l| !ag(&l[0])) && ag(g) && gauges.get(i + 1).is_some_and(|n| ag(n));
            match lines.last_mut() {
                Some(l) if l.len() == 1 && !split_pair => l.push(g.clone()),
                _ => lines.push(vec![g.clone()]),
            }
        }
        let rows: Vec<GaugeRow> = lines
            .iter()
            .map(|c| GaugeRow { a: c[0].clone(), b: c.get(1).cloned().unwrap_or_default(), two: c.len() == 2 })
            .collect();
        reconcile(&self.gauges, rows, |r| r.a.title.clone());

        let loaded: Vec<LoadedData> = self
            .local
            .iter()
            .map(|m| LoadedData {
                name: m.name.clone().into(),
                source: [Some(m.runner.clone()), m.detail.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ").into(),
            })
            .collect();
        if p.get_loaded().iter().ne(loaded.iter().cloned()) {
            p.set_loaded(ModelRc::new(VecModel::from(loaded)));
        }
        self.render_tracking();

        self.tray.update(self.status());
    }

    /// What the tray icon shows.
    fn status(&self) -> icon::Status {
        let model = self.list.model();
        icon::Status {
            needs_you: model.needs_you.len(),
            ready: model.ready.len(),
            running: model.running_count(),
            warning: !self.list.notices().is_empty(),
            summary: self.list.spoken_summary(),
        }
    }

    fn refresh(&self) {
        if let Some(w) = &self.worker {
            w.send(worker::Cmd::Refresh);
        }
    }

    // MARK: Actions

    fn mark_done(&mut self, key: &str) {
        let Some(id) = SessionKey::parse(key) else { return };
        let model = self.list.model();
        let group = if model.needs_you.iter().any(|r| r.id == id) { Group::Needs } else { Group::Ready };
        let Some(row) = self.list.row(&id).cloned() else { return };
        if !self.list.mark_done(&id, row.since, now()) {
            return;
        }
        if !self.reduce_motion() {
            self.finishing.push(Finishing { row, group });
            let key = key.to_string();
            slint::Timer::single_shot(FINISH_TIME, move || {
                with_app(|app| {
                    app.finishing.retain(|f| f.row.id.token() != key);
                    app.render();
                });
            });
        }
        self.render();
        // Clear the Undo once its time is up.
        slint::Timer::single_shot(Duration::from_secs_f64(watcher_core::list::UNDO_WINDOW + 0.05), || {
            with_app(|app| app.render());
        });
    }

    fn undo(&mut self) {
        if let Some(row) = self.list.undoable(now()) {
            let id = row.id.clone();
            self.finishing.retain(|f| f.row.id != id);
        }
        self.list.undo_done(now());
        self.render();
    }

    fn show_done_again(&mut self) {
        self.finishing.clear();
        self.list.show_done_again();
        self.render();
    }

    /// Opens the session in its own app, or just the app when there is no link for it.
    fn open_row(&mut self, key: &str) {
        let Some(id) = SessionKey::parse(key) else { return };
        let row = self.list.row(&id).cloned();
        // A session started outside the agent's own app has nowhere to open.
        if row.as_ref().is_some_and(|r| !can_open(r)) {
            return;
        }
        self.hide();
        let url = row.and_then(|r| r.link).unwrap_or_else(|| match id.app {
            AgentApp::Claude => "claude://".into(),
            AgentApp::Codex => "codex://".into(),
            AgentApp::Cursor => "cursor://".into(),
            AgentApp::Antigravity => "antigravity://".into(),
            AgentApp::Other => String::new(),
        });
        if !url.is_empty() {
            platform::open_url(&url);
        }
    }

    fn set_sound(&mut self, on: bool) {
        self.settings.play_completion_sound = on;
        self.settings.save();
        self.render();
    }

    /// Turns one app on or off, saves it, and reads again.
    fn toggle(&mut self, s: SwitchData) {
        let on = !s.on;
        match s.kind.as_str() {
            "app" => match Agent::parse(&s.id) {
                Some(app) => self.settings.tracking.set_app(app, on),
                None => return,
            },
            "linked" => return self.toggle_linked(&s.id),
            _ => return,
        }
        self.settings.save();
        // Redraw now, so the switch and the dials answer at once; the reader follows.
        self.render();
        if let Some(w) = &self.worker {
            w.send(worker::Cmd::Tracking(self.settings.tracking.clone()));
        }
    }

    // MARK: The window

    /// Opens the panel, or closes it if it's open. `anchor` is the tray icon's right edge and
    /// middle in physical pixels.
    fn toggle_panel(&mut self, anchor: Option<(f64, f64)>) {
        if self.open {
            return self.hide();
        }
        // The click that closes the panel from outside can be the same one that lands here.
        if self.closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(200)) {
            return;
        }
        self.show(anchor);
    }

    fn show(&mut self, anchor: Option<(f64, f64)>) {
        let pointer = platform::pointer();
        let anchor = anchor.or(pointer);
        let screen = platform::work_area(anchor);
        let s = screen.scale;
        let (left, top, right, bottom) = (screen.x, screen.y, screen.x + screen.width, screen.y + screen.height);
        // Without a click to go by (a second launch, Open Watcher in the menu): the corner of the
        // work area nearest the taskbar.
        let anchor = anchor.filter(|_| true).unwrap_or((right - GAP * s, if screen.taskbar_top { top + 1.0 } else { bottom - 1.0 }));
        let bottom_edge = anchor.1 > top + (bottom - top) / 2.0;

        let max_height = ((screen.height / s) - 24.0).max(200.0);
        let p = self.panel.clone_strong();
        p.set_panel_max(max_height as f32);
        p.set_edge_top(!bottom_edge);
        let height = (max_height + 2.0 * MARGIN) * s;
        let margin = MARGIN * s;
        let gap = GAP * s;
        // Line up the panel's right edge with the icon, then keep it on screen.
        let panel_left = (anchor.0 - WIDTH * s).min(right - gap - WIDTH * s).max(left + gap);
        let y = if bottom_edge { bottom - gap + margin - height } else { top + gap - margin };
        p.window().set_position(slint::PhysicalPosition::new((panel_left - margin).round() as i32, y.round() as i32));

        self.open = true;
        self.generation += 1;
        self.focused = false;
        self.known = None;
        self.review_count = FIRST_REVIEWS;
        p.set_tracking_open(false);
        p.set_picker_open(false);
        p.set_server_entry(false);
        p.set_menu_open(false);
        p.set_shown(false);
        p.global::<Theme>().set_settled(false);
        self.render();
        let p = &self.panel;
        if let Err(e) = p.show() {
            eprintln!("Watcher couldn't show its panel: {e}");
            self.open = false;
            return;
        }
        platform::after_show(p);
        p.invoke_focus_panel();
        // The panel slides in once the window is on screen (see after_show);
        // this is only a fallback should that never be seen.
        let weak = p.as_weak();
        slint::Timer::single_shot(Duration::from_millis(400), move || {
            if let Some(p) = weak.upgrade() {
                p.set_shown(true);
            }
        });
        let generation = self.generation;
        slint::Timer::single_shot(SETTLE_TIME, move || {
            with_app(|app| {
                if app.open && app.generation == generation {
                    app.panel.global::<Theme>().set_settled(true);
                }
            });
        });
        snapshot_later(p);
        // Read the apps again for the freshest list.
        self.refresh();
    }

    fn hide(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.focused = false;
        self.closed_at = Some(Instant::now());
        self.known = None;
        self.pending.clear();
        self.arrival_timers.clear();
        self.generation += 1;
        self.panel.set_shown(false);
        self.panel.set_menu_open(false);
        self.panel.global::<Theme>().set_settled(false);
        // Rows still folding away are simply gone next time.
        for l in &mut self.leaving {
            l.clear();
        }
        self.render();
        if self.reduce_motion() {
            let _ = self.panel.hide();
            return;
        }
        // Fade out, then let the window go, unless it was opened again meanwhile.
        let generation = self.generation;
        slint::Timer::single_shot(CLOSE_TIME, move || {
            with_app(|app| {
                if !app.open && app.generation == generation {
                    let _ = app.panel.hide();
                }
            });
        });
    }
}

/// False for sessions Watcher can only report, like an agent in a terminal.
fn can_open(row: &Row) -> bool {
    row.link.is_some() || (row.id.app != AgentApp::Other && row.via.is_none())
}

/// Brings a group's rows in line with `rows`. Rows that are gone stay a moment, marked as
/// leaving, so they fold away instead of vanishing. Returns whether any row stays put, and
/// whether some are still folding.
fn sync(model: &VecModel<RowData>, mut rows: Vec<RowData>, leaving: &mut HashMap<SharedString, Instant>, animate: bool) -> (bool, bool) {
    let keep: HashSet<SharedString> = rows.iter().map(|r| r.key.clone()).collect();
    // A row that came back stops leaving.
    leaving.retain(|k, _| !keep.contains(k));
    if animate {
        let old: Vec<RowData> = model.iter().collect();
        for (i, r) in old.iter().enumerate() {
            if keep.contains(&r.key) {
                continue;
            }
            let since = *leaving.entry(r.key.clone()).or_insert_with(Instant::now);
            if since.elapsed() >= LEAVE_TIME {
                leaving.remove(&r.key);
                continue;
            }
            // Where it was: just after the nearest row above it that's still here.
            let at = old[..i].iter().rev().find_map(|o| rows.iter().position(|x| x.key == o.key)).map_or(0, |p| p + 1);
            rows.insert(at, RowData { leaving: true, ..r.clone() });
        }
    } else {
        leaving.clear();
    }
    // Each row keeps the space below it only while a staying row follows.
    let mut after = false;
    for r in rows.iter_mut().rev() {
        r.gap = after;
        after |= !r.leaving;
    }
    // The grow-in plays once, when a row is made.
    for r in rows.iter_mut() {
        if let Some(c) = model.iter().find(|c| c.key == r.key) {
            r.arrive = c.arrive;
        }
    }
    reconcile(model, rows, |r| r.key.clone());
    (after, !leaving.is_empty())
}

/// Brings a model in line with `rows`, by key: items that stay keep their element, so hover,
/// focus and animations carry on.
fn reconcile<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>, key: impl Fn(&T) -> SharedString) {
    let keep: HashSet<SharedString> = rows.iter().map(&key).collect();
    for i in (0..model.row_count()).rev() {
        if model.row_data(i).is_some_and(|r| !keep.contains(&key(&r))) {
            model.remove(i);
        }
    }
    for (i, row) in rows.into_iter().enumerate() {
        match model.row_data(i) {
            Some(c) if key(&c) == key(&row) => {
                if c != row {
                    model.set_row_data(i, row);
                }
            }
            _ => {
                let k = key(&row);
                if let Some(j) = (i + 1..model.row_count()).find(|&j| model.row_data(j).is_some_and(|r| key(&r) == k)) {
                    model.remove(j);
                }
                model.insert(i, row);
            }
        }
    }
    while model.row_count() > keep.len() {
        model.remove(model.row_count() - 1);
    }
}

/// Shown with --sample, so every part of the panel has something in it.
fn sample_models() -> (BTreeMap<String, String>, Vec<LocalModel>) {
    let seen = [("claude-opus-5-5", "Claude"), ("claude-sonnet-5-6", "VS Code"), ("gpt-5.5", "Codex"), ("llama3.2:3b", "Ollama")];
    let local = vec![LocalModel { runner: "Ollama".into(), name: "llama3.2:3b".into(), detail: Some("2.0 GB on the GPU".into()) }];
    (seen.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), local)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let sample = args.iter().any(|a| a == "--sample");
    let open_now = args.iter().any(|a| a == "--open");

    // A second launch opens the running Watcher's panel, then leaves.
    let Some(instance) = platform::single_instance() else {
        return;
    };

    platform::select_backend();

    let panel = match Panel::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Watcher couldn't start: {e}");
            std::process::exit(1);
        }
    };
    panel.global::<Theme>().set_reduce(platform::reduce_motion());

    let mut settings = Settings::load();
    if settings.tracking.only_apps() && !sample {
        settings.save();
    }
    let data = Paths::data_dir();
    let list = if sample {
        let mut list = SessionList::new(vec![], None);
        let t = now();
        let week = |used: f64, days: f64| UsageWindow::new(used, Some(10080), Some(t + days * 86400.0));
        let usage = Usage {
            codex: Some(CodexUsage { primary: week(22.0, 3.0), secondary: None, limit_reached: false, recorded_at: t }),
            claude: Some(ClaudeUsage { limited_until: None, five_hour: Some(UsageWindow::new(38.0, Some(300), Some(t + 2.5 * 3600.0))), weekly: Some(week(70.0, 5.0)) }),
        };
        list.update(SessionSnapshot { rows: sample::sample_rows(t), usage, ..Default::default() }, t);
        list
    } else {
        let mut list = SessionList::new(vec![], Some(data.join("done.json")));
        // Something to show before the first read finishes.
        list.update(SessionSnapshot::default(), now());
        list
    };
    let (seen, local) = if sample { sample_models() } else { Default::default() };

    let needs = Rc::new(VecModel::<RowData>::default());
    let ready = Rc::new(VecModel::<RowData>::default());
    let running = Rc::new(VecModel::<RowData>::default());
    panel.set_needs(needs.clone().into());
    panel.set_ready(ready.clone().into());
    panel.set_running(running.clone().into());
    let gauges = Rc::new(VecModel::<GaugeRow>::default());
    let sources = Rc::new(VecModel::<SwitchData>::default());
    let missing = Rc::new(VecModel::<SwitchData>::default());
    let linked = Rc::new(VecModel::<SwitchData>::default());
    panel.set_gauges(gauges.clone().into());
    panel.set_sources(sources.clone().into());
    panel.set_missing(missing.clone().into());
    panel.set_linked(linked.clone().into());

    // MARK: Callbacks from the panel
    panel.on_open_row(|key| {
        with_app(|a| a.open_row(&key));
    });
    panel.on_mark_done(|key| {
        with_app(|a| a.mark_done(&key));
    });
    panel.on_undo(|| {
        with_app(|a| a.undo());
    });
    panel.on_more(|| {
        with_app(|a| {
            a.review_count += 24;
            a.render();
        });
    });
    panel.on_toggle_sound(|| {
        with_app(|a| {
            let on = !a.settings.play_completion_sound;
            a.set_sound(on)
        });
    });
    panel.on_preview_sound(sound::play);
    panel.on_show_done_again(|| {
        with_app(|a| a.show_done_again());
    });
    panel.on_quit(quit);
    panel.on_toggle(|s| {
        with_app(|a| a.toggle(s));
    });
    panel.on_account_action(|row, what| {
        with_app(|a| a.account_action(row, &what));
    });
    panel.on_link(|id| {
        with_app(|a| a.link(&id));
    });
    panel.on_remove_linked(|id| {
        with_app(|a| a.remove_linked(&id));
    });
    panel.on_add_server(|text| {
        with_app(|a| a.add_server(&text));
    });
    panel.on_dismiss(|| {
        with_app(|a| a.hide());
    });
    panel.on_opened_tracking(|| {
        with_app(|a| {
            a.refresh_found();
            a.render_tracking();
            a.refresh();
        });
    });
    let weak = panel.as_weak();
    panel.on_hit_area(move |x, y, w, h| {
        if let Some(p) = weak.upgrade() {
            platform::set_input_region(p.window(), x, y, w, h);
        }
    });
    platform::watch_focus(&panel, |focused| {
        with_app(|a| {
            if focused {
                a.focused = true;
            } else if a.focused && a.open {
                // Only after it had focus: some window managers report a loss before the first focus arrives.
                a.hide();
            }
        });
    });
    panel.window().on_close_requested(|| {
        with_app(|a| a.hide());
        slint::CloseRequestResponse::KeepWindowShown
    });

    let mut tray = tray::Tray::new();
    tray.set_reduce_motion(platform::reduce_motion());
    let worker = (!sample).then(|| {
        let mut sessions = RecentSessions::new(Paths::system(), None, Some(data.join("reviews.json")));
        sessions.tracking = settings.tracking.clone();
        worker::start(sessions, |snapshot| post(move |app| app.apply(snapshot)))
    });

    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            panel,
            list,
            settings,
            seen,
            local,
            finishing: vec![],
            pending: HashSet::new(),
            arriving: HashSet::new(),
            known: None,
            arrival_timers: vec![],
            review_count: FIRST_REVIEWS,
            needs,
            ready,
            running,
            leaving: Default::default(),
            leave_timer: false,
            gauges,
            sources,
            missing,
            linked,
            accounts: Default::default(),
            home: Paths::system().home,
            generation: 0,
            worker,
            tray,
            open: false,
            focused: false,
            closed_at: None,
            sample,
            measure: format::Measure::new(),
        })
    });
    with_app(|a| {
        if !a.sample {
            a.tidy_sign_ins();
        }
        a.refresh_found();
        a.send_linked();
        a.render();
    });

    instance.listen(|| post(|app| app.toggle_panel(None)));
    if open_now || sample {
        let _ = slint::invoke_from_event_loop(|| {
            with_app(|a| a.show(None));
        });
    }

    // Ages ("4m") move on even when nothing else changes.
    let ages = slint::Timer::default();
    ages.start(slint::TimerMode::Repeated, Duration::from_secs(30), || {
        with_app(|a| a.render());
    });

    if let Err(e) = slint::run_event_loop_until_quit() {
        eprintln!("Watcher stopped: {e}");
    }
    APP.with(|a| a.borrow_mut().take());
}

/// Quits Watcher. The panel closing never does; only this.
pub fn quit() {
    with_app(|a| {
        let _ = a.panel.hide();
        if a.sample {
            eprintln!("Watcher (sample) quit");
        }
    });
    let _ = slint::quit_event_loop();
}

/// A press landed outside the open panel. Called on the event loop.
#[allow(dead_code)]
pub fn clicked_outside() {
    with_app(|a| a.hide());
}

/// Called by the tray, from any thread.
pub fn tray_clicked(anchor: Option<(f64, f64)>) {
    post(move |app| app.toggle_panel(anchor));
}

#[allow(dead_code)]
fn _assert_send() {
    fn is_send<T: Send>() {}
    is_send::<SessionSnapshot>();
    let _ = HashMap::<u8, u8>::new();
}

/// For checking the look during development: `WATCHER_SNAPSHOT=file.png` saves what the panel
/// drew a moment after it opened.
/// Writes a picture of the panel, as RGBA turned into PNG.
fn save_shot(p: &Panel, path: &std::path::Path) {
    let Ok(shot) = p.window().take_snapshot() else { return eprintln!("snapshot failed") };
    let Some(mut pixmap) = tiny_skia::Pixmap::new(shot.width(), shot.height()) else { return };
    for (dst, src) in pixmap.pixels_mut().iter_mut().zip(shot.as_slice()) {
        let a = src.a;
        let pm = |c: u8| ((c as u16 * a as u16) / 255) as u8;
        *dst = tiny_skia::PremultipliedColorU8::from_rgba(pm(src.r), pm(src.g), pm(src.b), a).unwrap();
    }
    if let Err(e) = pixmap.save_png(path) {
        eprintln!("snapshot failed: {e}");
    }
}

/// For checking motion: `WATCHER_FILM=dir` saves a frame every 16 ms from opening, and
/// `WATCHER_FILM_PAGE=ms` switches to Tracking (and back, twice as late) to film the page change.
fn film(panel: &Panel) {
    let Some(dir) = std::env::var_os("WATCHER_FILM").map(PathBuf::from) else { return };
    let _ = std::fs::create_dir_all(&dir);
    let page: Option<u64> = std::env::var("WATCHER_FILM_PAGE").ok().and_then(|v| v.parse().ok());
    let start = Instant::now();
    let n = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let weak = panel.as_weak();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
        let Some(p) = weak.upgrade() else { return };
        let ms = start.elapsed().as_millis() as u64;
        if let Some(at) = page {
            if ms >= at && !p.get_tracking_open() && ms < at * 2 {
                p.set_tracking_open(true);
            } else if ms >= at * 2 && p.get_tracking_open() {
                p.set_tracking_open(false);
            }
        }
        let i = n.get();
        n.set(i + 1);
        // Raw RGBA, so saving doesn't slow the frames down.
        if i < 400 {
            if let Ok(shot) = p.window().take_snapshot() {
                let bytes: Vec<u8> = shot.as_slice().iter().flat_map(|c| [c.r, c.g, c.b, c.a]).collect();
                let _ = std::fs::write(dir.join(format!("{i:03}-{ms:05}-{}x{}.rgba", shot.width(), shot.height())), bytes);
            }
        }
    });
    std::mem::forget(timer);
}

fn snapshot_later(panel: &Panel) {
    film(panel);
    let Some(path) = std::env::var_os("WATCHER_SNAPSHOT") else { return };
    match std::env::var("WATCHER_SNAPSHOT_VIEW").as_deref() {
        Ok("menu") => panel.set_menu_open(true),
        Ok("tracking") => panel.set_tracking_open(true),
        Ok("missing") => {
            panel.set_tracking_open(true);
            panel.set_missing_open(true);
        }
        Ok("link") => {
            panel.set_tracking_open(true);
            panel.set_picker_open(true);
        }
        _ => {}
    }
    let weak = panel.as_weak();
    let wait: u64 = std::env::var("WATCHER_SNAPSHOT_WAIT").ok().and_then(|w| w.parse().ok()).unwrap_or(900);
    slint::Timer::single_shot(Duration::from_millis(wait), move || {
        let Some(p) = weak.upgrade() else { return };
        save_shot(&p, std::path::Path::new(&path));
    });
}
