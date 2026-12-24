// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icon;
mod panel;
mod sound;
mod tray;

use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;
use watcher_core::detect::LocalModel;
use watcher_core::model::model_name;
use watcher_core::*;

/// Everything the panel draws. Built after each change and sent whole.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Payload {
    needs_you: Vec<RowView>,
    ready: Vec<RowView>,
    running: Vec<RowView>,
    running_count: usize,
    notices: Vec<&'static str>,
    has_warning: bool,
    usage: UsageView,
    undoable: Option<RowView>,
    sound: bool,
    sample: bool,
    now: f64,
    tracking: TrackingView,
    local_models: Vec<LocalModel>,
}

/// The Tracking screen: every source, and every model seen or turned off.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TrackingView {
    sources: Vec<Switch>,
    models: Vec<Switch>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Switch {
    id: String,
    label: String,
    detail: String,
    on: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct RowView {
    key: String,
    app: &'static str,
    title: String,
    source: String,
    branch: Option<String>,
    state: SessionState,
    detail: Option<String>,
    since: f64,
    can_be_done: bool,
    has_link: bool,
    /// False for sessions Watcher can only report, like an agent in a terminal.
    can_open: bool,
}

impl RowView {
    fn new(row: &Row) -> Self {
        RowView {
            key: row.id.token(),
            app: row.id.app.name(),
            title: row.title.clone(),
            source: row.source(),
            branch: row.branch.clone(),
            state: row.state.clone(),
            detail: row.detail(),
            since: row.since,
            can_be_done: row.can_be_done(),
            has_link: row.link.is_some(),
            can_open: row.link.is_some() || (row.id.app != AgentApp::Other && row.via.is_none()),
        }
    }
}

pub struct Watcher {
    list: Mutex<SessionList>,
    sessions: Mutex<Option<RecentSessions>>,
    settings: Mutex<Settings>,
    /// Models from the latest refresh: every one seen, and the ones loaded in local runners.
    seen: Mutex<(BTreeMap<String, String>, Vec<LocalModel>)>,
    refreshing: AtomicBool,
    sample: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(default = "yes")]
    play_completion_sound: bool,
    #[serde(default)]
    tracking: Tracking,
}

fn yes() -> bool {
    true
}

fn settings_file() -> PathBuf {
    Paths::data_dir().join("settings.json")
}

impl Watcher {
    fn new(sample: bool) -> Self {
        let data = Paths::data_dir();
        let list = if sample {
            let mut list = SessionList::new(vec![], None);
            list.update(SessionSnapshot { rows: sample::sample_rows(now()), ..Default::default() }, now());
            list
        } else {
            SessionList::new(vec![], Some(data.join("done.json")))
        };
        let settings: Settings = std::fs::read(settings_file())
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or(Settings { play_completion_sound: true, tracking: Tracking::default() });
        let sessions = (!sample).then(|| {
            let mut s = RecentSessions::new(Paths::system(), None, Some(data.join("reviews.json")));
            s.tracking = settings.tracking.clone();
            s
        });
        let seen = if sample { sample_models() } else { Default::default() };
        Watcher {
            list: Mutex::new(list),
            sessions: Mutex::new(sessions),
            settings: Mutex::new(settings),
            seen: Mutex::new(seen),
            refreshing: AtomicBool::new(false),
            sample,
        }
    }

    fn sound(&self) -> bool {
        self.settings.lock().unwrap().play_completion_sound
    }

    pub fn payload(&self) -> Payload {
        let now = now();
        let list = self.list.lock().unwrap();
        let model = list.model();
        let rows = |r: &[Row]| r.iter().map(RowView::new).collect();
        Payload {
            needs_you: rows(&model.needs_you),
            ready: rows(&model.ready),
            running: rows(&model.running),
            running_count: model.running_count(),
            notices: list.notices().iter().map(|w| w.message()).collect(),
            has_warning: list.has_warning(),
            usage: list.usage().view(),
            undoable: list.undoable(now).map(RowView::new),
            sound: self.sound(),
            sample: self.sample,
            now,
            tracking: self.tracking_view(),
            local_models: self.seen.lock().unwrap().1.clone(),
        }
    }

    fn tracking_view(&self) -> TrackingView {
        let tracking = self.settings.lock().unwrap().tracking.clone();
        let mut models = self.seen.lock().unwrap().0.clone();
        // A model that's off may not be seen anymore. It stays listed so it can be turned back on.
        for m in &tracking.off_models {
            models.entry(m.clone()).or_insert_with(|| "Not seen lately".into());
        }
        TrackingView {
            sources: Source::ALL
                .iter()
                .map(|s| Switch { id: s.id().into(), label: s.label().into(), detail: s.detail().into(), on: tracking.tracks(*s) })
                .collect(),
            models: models
                .into_iter()
                .map(|(id, place)| Switch { label: model_name(&id), on: tracking.tracks_model(Some(&id)), detail: place, id })
                .collect(),
        }
    }

    fn save_settings(settings: &Settings) {
        let saved = std::fs::create_dir_all(Paths::data_dir())
            .and_then(|_| watcher_core::util::write_atomic(&settings_file(), &serde_json::to_vec(settings).unwrap_or_default()));
        if let Err(e) = saved {
            eprintln!("Watcher couldn't save settings: {e}");
        }
    }

    /// What the tray icon shows.
    pub fn status(&self) -> icon::Status {
        let list = self.list.lock().unwrap();
        let model = list.model();
        icon::Status {
            needs_you: model.needs_you.len(),
            ready: model.ready.len(),
            running: model.running_count(),
            warning: !list.notices().is_empty(),
            summary: list.spoken_summary(),
        }
    }
}

/// Reads every app again, then updates the panel and the tray. Runs off the main thread.
pub fn refresh(app: &AppHandle) {
    let watcher = app.state::<Watcher>();
    if watcher.refreshing.swap(true, Ordering::SeqCst) {
        return;
    }
    let snapshot = watcher.sessions.lock().unwrap().as_mut().map(|s| s.snapshot(now()));
    if let Some(mut snapshot) = snapshot {
        *watcher.seen.lock().unwrap() = (std::mem::take(&mut snapshot.models), std::mem::take(&mut snapshot.local_models));
        let finished = watcher.list.lock().unwrap().update(snapshot, now());
        if finished && watcher.sound() {
            sound::play();
        }
    }
    watcher.refreshing.store(false, Ordering::SeqCst);
    changed(app);
}

/// Sends the new state to the panel and the tray.
pub fn changed(app: &AppHandle) {
    let watcher = app.state::<Watcher>();
    let _ = app.emit_to("panel", "state", watcher.payload());
    tray::update(app, watcher.status());
}

// MARK: Commands from the panel

#[tauri::command]
fn get_state(watcher: tauri::State<Watcher>) -> Payload {
    watcher.payload()
}

#[tauri::command]
fn mark_done(app: AppHandle, key: String, since: f64) {
    let Some(key) = SessionKey::parse(&key) else { return };
    let watcher = app.state::<Watcher>();
    let done = watcher.list.lock().unwrap().mark_done(&key, since, now());
    if done {
        changed(&app);
        // Clear the Undo once its time is up.
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(list_undo_window() + 0.05));
            changed(&app);
        });
    }
}

fn list_undo_window() -> f64 {
    watcher_core::list::UNDO_WINDOW
}

#[tauri::command]
fn undo_done(app: AppHandle) {
    app.state::<Watcher>().list.lock().unwrap().undo_done(now());
    changed(&app);
}

#[tauri::command]
fn show_done_again(app: AppHandle) {
    app.state::<Watcher>().list.lock().unwrap().show_done_again();
    changed(&app);
}

/// Opens the session in its own app, or just the app when there is no link for it.
#[tauri::command]
fn open_row(app: AppHandle, key: String) {
    let Some(key) = SessionKey::parse(&key) else { return };
    let row = app.state::<Watcher>().list.lock().unwrap().row(&key).cloned();
    // A session started outside the agent's own app has nowhere to open.
    if row.as_ref().map_or(false, |r| !RowView::new(r).can_open) {
        return;
    }
    let link = row.and_then(|r| r.link);
    panel::close(&app);
    let url = link.unwrap_or_else(|| match key.app {
        AgentApp::Claude => "claude://".into(),
        AgentApp::Codex => "codex://".into(),
        AgentApp::Cursor => "cursor://".into(),
        AgentApp::Antigravity => "antigravity://".into(),
        AgentApp::Other => String::new(),
    });
    if url.is_empty() {
        return;
    }
    if let Err(e) = app.opener().open_url(&url, None::<&str>) {
        eprintln!("Watcher couldn't open {}: {e}", key.app.name());
    }
}

#[tauri::command]
fn set_sound(app: AppHandle, on: bool) {
    let watcher = app.state::<Watcher>();
    let mut settings = watcher.settings.lock().unwrap();
    settings.play_completion_sound = on;
    Watcher::save_settings(&settings);
    drop(settings);
    changed(&app);
}

/// Turns one source or one model on or off, saves it, and reads again.
#[tauri::command]
fn set_tracking(app: AppHandle, source: Option<String>, model: Option<String>, on: bool) {
    let watcher = app.state::<Watcher>();
    let mut settings = watcher.settings.lock().unwrap();
    match (source.as_deref().and_then(Source::parse), model) {
        (Some(s), _) => settings.tracking.set_source(s, on),
        (None, Some(m)) if !m.is_empty() && m.len() <= 200 => settings.tracking.set_model(&m, on),
        _ => return,
    }
    Watcher::save_settings(&settings);
    let tracking = settings.tracking.clone();
    drop(settings);
    if let Some(s) = watcher.sessions.lock().unwrap().as_mut() {
        s.tracking = tracking;
    }
    changed(&app);
    let app = app.clone();
    std::thread::spawn(move || refresh(&app));
}

/// Shown with --sample, so the Tracking screen has something in it.
fn sample_models() -> (BTreeMap<String, String>, Vec<LocalModel>) {
    let seen = [("claude-opus-5-5", "Claude"), ("claude-sonnet-5-6", "VS Code"), ("gpt-5.5", "Codex"), ("llama3.2:3b", "Ollama")];
    let local = vec![LocalModel { runner: "Ollama".into(), name: "llama3.2:3b".into(), detail: Some("2.0 GB on the GPU".into()) }];
    (seen.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), local)
}

#[tauri::command]
fn preview_sound() {
    sound::play();
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn resize(app: AppHandle, height: f64) {
    panel::fit(&app, height);
}

#[tauri::command]
fn hide_panel(app: AppHandle) {
    panel::close(&app);
}

fn main() {
    // Under Wayland, windows can't place themselves or stay on top. XWayland can.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("GDK_BACKEND").is_none() {
        std::env::set_var("GDK_BACKEND", "x11");
    }
    let sample = std::env::args().any(|a| a == "--sample");
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| panel::toggle(app, None)))
        .plugin(tauri_plugin_opener::init())
        .manage(Watcher::new(sample))
        .manage(panel::PanelState::default())
        .invoke_handler(tauri::generate_handler![
            get_state, mark_done, undo_done, show_done_again, open_row, set_sound, set_tracking, preview_sound, quit, resize, hide_panel
        ])
        .setup(|app| {
            panel::create(app.handle())?;
            tray::create(app.handle())?;
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                refresh(&handle);
                std::thread::sleep(Duration::from_secs(10));
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Watcher couldn't start")
        .run(|_, event| {
            // Closing the panel never quits. Only Quit Watcher does.
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event {
                api.prevent_exit();
            }
        });
}
