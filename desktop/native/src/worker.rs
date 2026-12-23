//! Reads the agents' files off the UI thread.
//!
//! The list updates the moment a file changes: the OS reports writes in the agents' folders,
//! and a short quiet period gathers a burst of writes into one read. A two-second tick catches
//! what files can't show, like a process that quit or a model a local runner just loaded.

use crate::AccountState;
use notify::{EventKind, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use watcher_core::*;

pub enum Cmd {
    /// Read now: the panel just opened.
    Refresh,
    /// A watched file changed.
    Changed,
    Tracking(Tracking),
    /// Usage the accounts reported.
    Live(Live),
}

pub enum Live {
    Claude(ClaudeUsage),
    Codex(CodexUsage),
    /// From Google's Antigravity CLI: 5-hour and weekly limits for each model group.
    Antigravity(Vec<antigravity::Group>),
}

/// An account Watcher asks for usage: this computer's own sign-in for an app (key is the app's
/// id, no folder), or one linked in Tracking (key is its id). A linked Claude or Codex account
/// is saved in a folder of Watcher's; Antigravity's sign-in is the computer's own keyring.
#[derive(Clone, PartialEq)]
pub struct Account {
    pub key: String,
    pub app: App,
    pub folder: Option<PathBuf>,
}

impl Account {
    fn credentials(&self, home: &std::path::Path) -> PathBuf {
        match (&self.folder, self.app) {
            (Some(d), App::Claude) => d.join(".credentials.json"),
            (Some(d), _) => d.join("auth.json"),
            (None, App::Claude) => account::claude_credentials(home),
            (None, _) => account::codex_credentials(home),
        }
    }
}

pub struct Handle(Sender<Cmd>, Sender<Ask>);

impl Handle {
    pub fn send(&self, cmd: Cmd) {
        if let Cmd::Tracking(t) = &cmd {
            let _ = self.1.send(Ask::Tracking(t.clone()));
        }
        if let Cmd::Refresh = &cmd {
            let _ = self.1.send(Ask::Soon);
        }
        let _ = self.0.send(cmd);
    }

    /// The accounts linked in Tracking changed.
    pub fn linked(&self, accounts: Vec<Account>) {
        let _ = self.1.send(Ask::Linked(accounts));
    }

    /// Ask this account now: a sign-in for it just finished.
    pub fn ask_now(&self, key: &str) {
        let _ = self.1.send(Ask::Now(key.to_string()));
    }
}

enum Ask {
    /// The panel opened: ask again if the last answer is getting old.
    Soon,
    Tracking(Tracking),
    Linked(Vec<Account>),
    Now(String),
}

/// How often to ask each account while all is well. Limits move slowly; the apps' own logs
/// fill the gaps between asks.
const ASK_EVERY: Duration = Duration::from_secs(120);
/// When the panel opens, figures older than this are fetched again.
const STALE: Duration = Duration::from_secs(30);
/// After "too many requests", or a reply Watcher couldn't use.
const BACK_OFF: Duration = Duration::from_secs(300);
/// Antigravity is asked through a program, not a web request.
const ANTIGRAVITY_EVERY: Duration = Duration::from_secs(300);

/// Asks Anthropic and OpenAI for usage, on its own thread so a slow network never holds up the list.
fn start_accounts(tracking: Tracking, home: PathBuf, deliver: Sender<Cmd>) -> Sender<Ask> {
    let (tx, rx) = channel::<Ask>();
    std::thread::Builder::new()
        .name("watcher-accounts".into())
        .spawn(move || {
            let mut tracking = tracking;
            let mut linked: Vec<Account> = Vec::new();
            // When each account was last asked, and when it may be asked next.
            let mut asked: HashMap<String, Instant> = HashMap::new();
            let mut next: HashMap<String, Instant> = HashMap::new();
            loop {
                let mut soon = false;
                let mut list: Vec<Account> = Vec::new();
                if tracking.account_usage() {
                    for app in [App::Claude, App::Codex] {
                        if tracking.tracks_app(app) {
                            list.push(Account { key: app.id().into(), app, folder: None });
                        }
                    }
                }
                list.extend(linked.iter().cloned());
                let wait = list
                    .iter()
                    .map(|a| next.get(&a.key).map_or(Duration::ZERO, |n| n.saturating_duration_since(Instant::now())))
                    .min()
                    .unwrap_or(ASK_EVERY);
                match rx.recv_timeout(wait.max(Duration::from_millis(50))) {
                    Ok(Ask::Soon) => soon = true,
                    Ok(Ask::Tracking(t)) => {
                        if !tracking.account_usage() && t.account_usage() {
                            next.clear();
                        }
                        tracking = t;
                        continue;
                    }
                    Ok(Ask::Linked(l)) => {
                        // A new account is asked straight away.
                        linked = l;
                        let keep: Vec<&String> = linked.iter().map(|a| &a.key).collect();
                        next.retain(|k, _| keep.contains(&k) || App::parse(k).is_some());
                        continue;
                    }
                    Ok(Ask::Now(key)) => {
                        next.insert(key, Instant::now());
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                for a in &list {
                    let due = next.get(&a.key).map_or(true, |n| Instant::now() >= *n);
                    let stale = soon && asked.get(&a.key).map_or(true, |t| t.elapsed() > STALE);
                    if !due && !stale {
                        continue;
                    }
                    asked.insert(a.key.clone(), Instant::now());
                    let now = now();
                    let file = a.credentials(&home);
                    let ((live, state), wait) = match a.app {
                        App::Claude => judge(account::claude_at(&file, now), Live::Claude),
                        // Each ask starts Google's CLI, so less often.
                        App::Antigravity => {
                            let (r, w) = judge(antigravity::usage(&home, now), Live::Antigravity);
                            (r, w.max(ANTIGRAVITY_EVERY))
                        }
                        _ => judge(account::codex_at(&file, now), Live::Codex),
                    };
                    next.insert(a.key.clone(), Instant::now() + wait);
                    let key = a.key.clone();
                    if a.key != a.app.id() {
                        crate::post(move |app| app.set_linked_usage(&key, state, live));
                        continue;
                    }
                    crate::post(move |app| app.set_account_state(&key, state));
                    if let Some(l) = live {
                        if deliver.send(Cmd::Live(l)).is_err() {
                            return;
                        }
                    }
                }
            }
        })
        .expect("Watcher couldn't start its account reader");
    tx
}

/// What to send on, when to ask next, and what to tell the person.
fn judge<T>(f: account::Fetch<T>, wrap: fn(T) -> Live) -> ((Option<Live>, AccountState), Duration) {
    match f {
        account::Fetch::Got(u) => ((Some(wrap(u)), AccountState::Live), ASK_EVERY),
        account::Fetch::Busy | account::Fetch::Failed(_) => ((None, AccountState::Unavailable), BACK_OFF),
        // Checked on disk, with no request: cheap to look again.
        account::Fetch::Expired => ((None, AccountState::Expired), ASK_EVERY),
        account::Fetch::SignedOut => ((None, AccountState::SignedOut), ASK_EVERY),
    }
}

const TICK: Duration = Duration::from_secs(2);
/// Writes come in bursts. Wait for this much quiet...
const QUIET: Duration = Duration::from_millis(120);
/// ...but never longer than this after the first one.
const MAX_WAIT: Duration = Duration::from_millis(300);

/// Folders the agents write to. Missing ones are tried again later, for apps installed after Watcher.
fn folders(paths: &Paths) -> Vec<(PathBuf, RecursiveMode)> {
    let home = &paths.home;
    let mut list = vec![
        (home.join(".claude").join("sessions"), RecursiveMode::NonRecursive),
        (home.join(".claude").join("projects"), RecursiveMode::Recursive),
        (home.join(".codex"), RecursiveMode::NonRecursive),
        (home.join(".codex").join("sessions"), RecursiveMode::Recursive),
        (home.join(".gemini").join("antigravity"), RecursiveMode::NonRecursive),
    ];
    for d in &paths.claude_details {
        list.push((d.clone(), RecursiveMode::Recursive));
    }
    if let Some(dir) = paths.cursor_catalog.parent() {
        list.push((dir.to_path_buf(), RecursiveMode::NonRecursive));
    }
    for f in &paths.claude_usage {
        if let Some(dir) = f.parent() {
            list.push((dir.to_path_buf(), RecursiveMode::NonRecursive));
        }
    }
    list
}

/// SQLite's shared-memory file changes on every read, even when nothing was written.
fn is_noise(path: &std::path::Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with("-shm") || n.ends_with(".lock"))
}

pub fn start(mut sessions: RecentSessions, deliver: impl Fn(SessionSnapshot) + Send + 'static) -> Handle {
    let (tx, rx) = channel::<Cmd>();
    let events = tx.clone();
    let paths = Paths::system();
    let accounts = start_accounts(sessions.tracking.clone(), paths.home.clone(), tx.clone());
    std::thread::Builder::new()
        .name("watcher-reader".into())
        .spawn(move || {
            let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(e) = res {
                    if matches!(e.kind, EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_))
                        && !e.paths.iter().all(|p| is_noise(p))
                    {
                        let _ = events.send(Cmd::Changed);
                    }
                }
            });
            let mut watcher = match watcher {
                Ok(w) => Some(w),
                Err(e) => {
                    eprintln!("Watcher can't follow file changes, so it reads every two seconds: {e}");
                    None
                }
            };
            let wanted = folders(&paths);
            let mut watched = vec![false; wanted.len()];
            let mut last_try = Instant::now() - Duration::from_secs(60);

            let read = |sessions: &mut RecentSessions| deliver(sessions.snapshot(now()));
            read(&mut sessions);
            loop {
                if let Some(w) = watcher.as_mut() {
                    if last_try.elapsed() > Duration::from_secs(30) {
                        last_try = Instant::now();
                        for (i, (dir, mode)) in wanted.iter().enumerate() {
                            if !watched[i] && dir.is_dir() {
                                watched[i] = w.watch(dir, *mode).is_ok();
                            }
                        }
                    }
                }
                match rx.recv_timeout(TICK) {
                    Ok(Cmd::Refresh) => read(&mut sessions),
                    Ok(Cmd::Live(l)) => {
                        take_live(&mut sessions, l);
                        read(&mut sessions);
                    }
                    Ok(Cmd::Tracking(t)) => {
                        set_tracking(&mut sessions, t);
                        read(&mut sessions);
                    }
                    Ok(Cmd::Changed) => {
                        let first = Instant::now();
                        let mut tracking = None;
                        loop {
                            let left = MAX_WAIT.saturating_sub(first.elapsed());
                            if left.is_zero() {
                                break;
                            }
                            match rx.recv_timeout(QUIET.min(left)) {
                                Ok(Cmd::Changed | Cmd::Refresh) => continue,
                                Ok(Cmd::Tracking(t)) => tracking = Some(t),
                                Ok(Cmd::Live(l)) => take_live(&mut sessions, l),
                                Err(RecvTimeoutError::Timeout) => break,
                                Err(RecvTimeoutError::Disconnected) => return,
                            }
                        }
                        if let Some(t) = tracking {
                            set_tracking(&mut sessions, t);
                        }
                        read(&mut sessions);
                    }
                    Err(RecvTimeoutError::Timeout) => read(&mut sessions),
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .expect("Watcher couldn't start its reader");
    Handle(tx, accounts)
}

fn set_tracking(sessions: &mut RecentSessions, t: Tracking) {
    if !t.account_usage() {
        sessions.live_claude = None;
        sessions.live_codex = None;
    }
    sessions.tracking = t;
}

fn take_live(sessions: &mut RecentSessions, live: Live) {
    match live {
        Live::Claude(u) => sessions.live_claude = Some((now(), u)),
        Live::Codex(u) => sessions.live_codex = Some(u),
        Live::Antigravity(_) => {}
    }
}
