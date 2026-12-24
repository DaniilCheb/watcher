//! Reads current sessions from local files and databases. Read-only.
//! A port of `RecentSessions.swift`; comments and rules follow the original.

use crate::detect::ProcessTable;
use crate::logs::{ClaudeTranscriptReader, CodexLogReader, CodexRollout, TranscriptInfo, Turn};
use crate::tracking::{App, Source, Tracking};
use crate::model::*;
use crate::paths::Paths;
use crate::usage::{ClaudeUsage, CodexUsage, Usage, UsageWindow};
use crate::util::*;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

type Json = Map<String, Value>;

#[derive(Clone)]
struct ClaudeDetail {
    title: Option<String>,
    summary: Option<String>,
    folder: Option<String>,
    /// Where Claude works now: a worktree, or the same as `folder`.
    working_folder: Option<String>,
    archived: bool,
    asks_user: bool,
    last_activity: Option<Time>,
    /// Set when the latest message ended in an error: `Limit` for a usage limit, otherwise `Error`.
    stopped: Option<Reason>,
}

impl ClaudeDetail {
    fn finished_state(&self, now: Time) -> SessionState {
        match &self.stopped {
            Some(Reason::Limit { resets: Some(r) }) if *r <= now => SessionState::needs(Reason::Limit { resets: None }),
            Some(reason) => SessionState::needs(reason.clone()),
            None if self.asks_user => SessionState::needs(Reason::Reply),
            None => SessionState::ready(),
        }
    }
}

/// The live Claude file goes away when its process exits. Keep just enough
/// information to look up the original review until it's archived or deleted.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct ClaudeReview {
    host: String,
    since: Time,
}

struct Thread {
    id: String,
    name: Option<String>,
    folder: Option<String>,
    path: Option<String>,
    branch: Option<String>,
    /// "vscode" for the desktop app, "cli" or "exec" for the terminal.
    source: String,
    model: Option<String>,
}

// Both catalogs can keep years of history, including abandoned approval requests.
/// How long a figure from the account counts, if Watcher can't ask again.
const LIVE_FOR: f64 = 15.0 * 60.0;

const RECENT_WINDOW: f64 = 7.0 * 24.0 * 3600.0;

pub struct RecentSessions {
    /// Which apps and models to read. Change it any time; the next refresh follows it.
    pub tracking: Tracking,
    /// Usage read from the accounts themselves. Newer than the logs, so it wins while it's fresh.
    pub live_claude: Option<(Time, ClaudeUsage)>,
    pub live_codex: Option<CodexUsage>,
    /// Running programs, read once per refresh when a source needs them.
    procs: Option<ProcessTable>,
    paths: Paths,
    review_file: Option<PathBuf>,
    reviews: BTreeMap<String, ClaudeReview>,
    saved_reviews: BTreeMap<String, ClaudeReview>,
    finished_limit: Option<usize>,
    detail_cache: HashMap<PathBuf, (Time, ClaudeDetail)>,
    log_reader: CodexLogReader,
    transcripts: ClaudeTranscriptReader,
    codex_branches: HashMap<PathBuf, Option<String>>,
    warnings: HashSet<SessionWarning>,
    saw_claude: bool,
    saw_local: bool,
    saw_cloud: bool,
    saw_cloud_settings: bool,
    seen_catalogs: HashSet<AgentApp>,
    codex_usage: Option<CodexUsage>,
    claude_limited_until: Option<Time>,
    claude_figures: Option<(Time, ClaudeUsage)>,
}

/// A row from SQLite, read the way `sqlite3_column_*` reads it.
struct Q<'a>(&'a rusqlite::Row<'a>);

impl Q<'_> {
    fn text(&self, i: usize) -> Option<String> {
        match self.0.get_ref(i).ok()? {
            ValueRef::Null => None,
            ValueRef::Integer(v) => Some(v.to_string()),
            ValueRef::Real(v) => Some(if v.fract() == 0.0 && v.abs() < 1e15 { format!("{v:.1}") } else { v.to_string() }),
            ValueRef::Text(t) | ValueRef::Blob(t) => Some(String::from_utf8_lossy(t).into_owned()),
        }
    }
    fn double(&self, i: usize) -> f64 {
        match self.0.get_ref(i) {
            Ok(ValueRef::Integer(v)) => v as f64,
            Ok(ValueRef::Real(v)) => v,
            Ok(ValueRef::Text(t)) => std::str::from_utf8(t).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0.0),
            _ => 0.0,
        }
    }
    fn int(&self, i: usize) -> i64 {
        match self.0.get_ref(i) {
            Ok(ValueRef::Integer(v)) => v,
            _ => self.double(i) as i64,
        }
    }
    fn is_number(&self, i: usize) -> bool {
        matches!(self.0.get_ref(i), Ok(ValueRef::Integer(_) | ValueRef::Real(_)))
    }
    fn is_null(&self, i: usize) -> bool {
        matches!(self.0.get_ref(i), Ok(ValueRef::Null))
    }
}

fn query(url: &Path, sql: &str, mut each: impl FnMut(&Q)) -> rusqlite::Result<()> {
    let db = Connection::open_with_flags(url, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(Duration::from_millis(250))?;
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        each(&Q(row));
    }
    Ok(())
}

fn columns(file: &Path, table: &str) -> rusqlite::Result<HashSet<String>> {
    let mut names = HashSet::new();
    query(file, &format!("PRAGMA table_info({table})"), |q| {
        if let Some(n) = q.text(1) {
            names.insert(n);
        }
    })?;
    Ok(names)
}

fn ms_date(value: Option<&Value>) -> Option<Time> {
    value?.as_f64().map(|v| v / 1000.0)
}

fn s(map: &Json, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_string)
}

fn obj<'a>(map: &'a Json, key: &str) -> Option<&'a Json> {
    map.get(key).and_then(Value::as_object)
}

fn truthy(map: &Json, key: &str) -> bool {
    map.get(key).and_then(Value::as_bool) == Some(true)
}

fn project(folder: Option<&str>) -> String {
    folder.map(last_component).unwrap_or_else(|| "Unknown folder".into())
}

/// Leaves out the main branch, where most work happens, and "HEAD", which Claude saves when there's no branch.
fn side_branch(name: Option<String>) -> Option<String> {
    name.filter(|n| !["", "HEAD", "main", "master"].contains(&n.as_str()))
}

fn title(saved: Option<&str>, folder: Option<&str>) -> String {
    let clean = one_line(saved.unwrap_or(""), 200);
    if !clean.is_empty() {
        return clean;
    }
    folder.map(last_component).unwrap_or_else(|| "Untitled session".into())
}

impl RecentSessions {
    /// A limit is useful for previews only. Live reviews stay visible until dismissed.
    pub fn new(paths: Paths, finished_limit: Option<usize>, review_file: Option<PathBuf>) -> Self {
        let saved: BTreeMap<String, ClaudeReview> = review_file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default();
        RecentSessions {
            tracking: Tracking::default(),
            live_claude: None,
            live_codex: None,
            procs: None,
            paths,
            review_file,
            reviews: saved.clone(),
            saved_reviews: saved,
            finished_limit,
            detail_cache: HashMap::new(),
            log_reader: CodexLogReader::default(),
            transcripts: ClaudeTranscriptReader::default(),
            codex_branches: HashMap::new(),
            warnings: HashSet::new(),
            saw_claude: false,
            saw_local: false,
            saw_cloud: false,
            saw_cloud_settings: false,
            seen_catalogs: HashSet::new(),
            codex_usage: None,
            claude_limited_until: None,
            claude_figures: None,
        }
    }

    fn home(&self, relative: &str) -> PathBuf {
        join(&self.paths.home, relative)
    }

    pub fn rows(&mut self, now: Time) -> Vec<Row> {
        self.snapshot(now).rows
    }

    pub fn snapshot(&mut self, now: Time) -> SessionSnapshot {
        self.warnings.clear();
        let mut ids = HashSet::new();
        let t = self.tracking.clone();
        let needs_procs = t.tracks(Source::ClaudeElsewhere) || t.tracks(Source::OtherAgents);
        self.procs = needs_procs.then(ProcessTable::scan);
        let claude = if t.tracks(Source::ClaudeDesktop) || t.tracks(Source::ClaudeElsewhere) { self.claude_rows(now) } else { vec![] };
        let codex = if t.tracks(Source::CodexDesktop) || t.tracks(Source::CodexTerminal) {
            self.codex_rows(now)
        } else {
            self.codex_usage = None;
            vec![]
        };
        let cloud = if t.tracks(Source::CodexCloud) { self.codex_cloud_rows(now) } else { vec![] };
        let cursor = if t.tracks(Source::Cursor) { self.cursor_rows(now) } else { vec![] };
        let antigravity = if t.tracks(Source::Antigravity) { self.antigravity_rows(now) } else { vec![] };
        let others = match (&self.procs, t.tracks(Source::OtherAgents)) {
            (Some(table), true) => table.agents(now),
            _ => vec![],
        };
        let sources = [claude, codex, cloud, cursor, antigravity, others];
        let mut rows = Vec::new();
        for source in sources {
            let unique: Vec<Row> = source.into_iter().filter(|r| ids.insert(r.id.clone())).collect();
            match self.finished_limit {
                None => rows.extend(unique),
                Some(limit) => {
                    let mut finished: Vec<Row> = unique.iter().filter(|r| r.can_be_done()).cloned().collect();
                    finished.sort_by(|a, b| b.since.partial_cmp(&a.since).unwrap_or(std::cmp::Ordering::Equal));
                    rows.extend(unique.into_iter().filter(|r| !r.can_be_done()));
                    rows.extend(finished.into_iter().take(limit));
                }
            }
        }
        if rows.is_empty() && !self.saw_claude && !self.saw_local && !self.saw_cloud && self.seen_catalogs.is_empty() && self.warnings.is_empty() {
            self.warnings.insert(SessionWarning::Missing);
        }
        // Every model seen, before Tracking hides any, so a hidden one can be turned back on.
        let mut models = BTreeMap::new();
        for r in &rows {
            if let Some(m) = &r.model {
                models.entry(m.clone()).or_insert_with(|| r.via.clone().unwrap_or_else(|| r.agent()));
            }
        }
        rows.retain(|r| t.tracks_model(r.model.as_deref()));
        let mut local_models = if t.tracks(Source::LocalModels) { crate::detect::local_models(&t.servers) } else { vec![] };
        for m in &local_models {
            models.entry(m.name.clone()).or_insert_with(|| m.runner.clone());
        }
        local_models.retain(|m| t.tracks_model(Some(&m.name)));
        self.procs = None;
        // Other agents never share their status, so they don't count as a problem.
        if rows.iter().any(|r| r.state == SessionState::Unknown && r.id.app != AgentApp::Other) {
            self.warnings.insert(SessionWarning::Unknown);
        }
        let live_claude = self.live_claude.as_ref().filter(|(at, _)| now - at < LIVE_FOR).map(|(_, u)| u.clone());
        let figures = live_claude.or_else(|| self.claude_usage_file());
        let mut claude = figures.clone().unwrap_or_default();
        claude.limited_until = self.claude_limited_until;
        // The newest of the account's figure and the one Codex last logged.
        let codex = [self.live_codex.as_ref().filter(|u| now - u.recorded_at < LIVE_FOR), self.codex_usage.as_ref()]
            .into_iter()
            .flatten()
            .max_by(|a, b| a.recorded_at.total_cmp(&b.recorded_at));
        let usage = Usage {
            codex: codex.filter(|_| t.tracks_app(App::Codex)).map(|u| u.current(now)),
            claude: if t.tracks_app(App::Claude) && (self.saw_claude || figures.is_some()) { Some(claude.current(now)) } else { None },
        };
        let warnings = SessionWarning::ALL.iter().copied().filter(|w| self.warnings.contains(w)).collect();
        SessionSnapshot { rows, warnings, usage, local_models, models }
    }

    // MARK: Claude

    fn claude_rows(&mut self, now: Time) -> Vec<Row> {
        let dir = self.home(".claude/sessions");
        let available = self.exists(&dir, SessionWarning::Claude);
        if available {
            self.saw_claude = true;
        } else if self.saw_claude {
            self.warnings.insert(SessionWarning::Claude);
        }
        if !available && self.reviews.is_empty() {
            return vec![];
        }
        let details = self.claude_detail_files();
        let detail_list: Vec<PathBuf> = details.values().cloned().collect();
        self.claude_limited_until = self.claude_limit(&detail_list, now);
        let live_files = if available { self.contents(&dir, SessionWarning::Claude) } else { vec![] };
        let mut rows = Vec::new();
        for file in live_files.iter().filter(|f| f.extension().map_or(false, |e| e == "json")) {
            let Some(live) = read_json(file) else {
                self.warnings.insert(SessionWarning::Claude);
                continue;
            };
            let Some(source) = s(&live, "entrypoint") else {
                self.warnings.insert(SessionWarning::Claude);
                continue;
            };
            let desktop = source == "claude-desktop";
            if !self.tracking.tracks(if desktop { Source::ClaudeDesktop } else { Source::ClaudeElsewhere }) {
                continue;
            }
            let id = s(&live, "sessionId").filter(|i| !i.is_empty());
            let pid = live.get("pid").and_then(Value::as_i64).filter(|p| *p > 0 && *p <= i32::MAX as i64);
            let (Some(id), Some(pid)) = (id, pid) else {
                self.warnings.insert(SessionWarning::Claude);
                continue;
            };
            if !process_alive(pid) {
                continue;
            }
            if !desktop {
                let row = self.claude_elsewhere_row(&live, file, &id, pid, &source, now);
                rows.push(row);
                continue;
            }
            let host = s(&live, "hostSessionId");
            let detail = host.as_ref().and_then(|h| details.get(h)).cloned().and_then(|f| self.claude_detail(&f));
            self.reviews.remove(&id);
            if detail.as_ref().map_or(false, |d| d.archived) {
                continue;
            }
            let mut since = ms_date(live.get("statusUpdatedAt")).or_else(|| modified(file)).unwrap_or(f64::MIN);
            let state = match s(&live, "status").as_deref() {
                Some("busy") => SessionState::Running,
                Some("waiting") => SessionState::needs(if s(&live, "waitingFor").as_deref() == Some("input needed") {
                    Reason::Question
                } else {
                    Reason::Permission { tool: None }
                }),
                Some("idle") => {
                    // A turn that ends with a question is saved as idle too.
                    let state = detail.as_ref().map_or(SessionState::ready(), |d| d.finished_state(now));
                    // Reopening the app also updates the saved status, so the last activity is the better time.
                    since = detail.as_ref().and_then(|d| d.last_activity).unwrap_or(since);
                    if let (Some(h), Some(_)) = (&host, &detail) {
                        self.reviews.insert(id.clone(), ClaudeReview { host: h.clone(), since });
                    }
                    state
                }
                _ => SessionState::Unknown,
            };
            let key = SessionKey::new(AgentApp::Claude, &id);
            let cwd = s(&live, "cwd");
            let folder = detail.as_ref().and_then(|d| d.folder.clone()).or(cwd.clone());
            let saved_title = detail.as_ref().and_then(|d| d.title.clone()).or_else(|| s(&live, "name"));
            let working = detail.as_ref().and_then(|d| d.working_folder.clone());
            let info = self.claude_info(&id, &[cwd, working]);
            let state = if state == SessionState::Running && info.asking { SessionState::needs(Reason::Question) } else { state };
            let mut row = Row::new(key.clone(), title(saved_title.as_deref(), folder.as_deref()), project(folder.as_deref()), state, since);
            row.branch = side_branch(info.branch);
            row.model = info.model;
            row.summary = detail.as_ref().and_then(|d| d.summary.as_deref()).map(|t| one_line(t, 200));
            row.link = session_link(&key, host.as_deref());
            rows.push(row);
        }
        let live: HashSet<String> = rows.iter().map(|r| r.id.id.clone()).collect();
        let tracks_desktop = self.tracking.tracks(Source::ClaudeDesktop);
        let pending: Vec<(String, ClaudeReview)> = self.reviews.iter().filter(|(id, _)| tracks_desktop && !live.contains(*id)).map(|(k, v)| (k.clone(), v.clone())).collect();
        for (id, review) in pending {
            let Some(file) = details.get(&review.host).cloned() else {
                if !self.warnings.contains(&SessionWarning::Claude) {
                    self.reviews.remove(&id);
                }
                continue;
            };
            let Some(detail) = self.claude_detail(&file) else { continue };
            if detail.archived {
                self.reviews.remove(&id);
                continue;
            }
            let key = SessionKey::new(AgentApp::Claude, &id);
            let mut row = Row::new(
                key.clone(),
                title(detail.title.as_deref(), detail.folder.as_deref()),
                project(detail.folder.as_deref()),
                detail.finished_state(now),
                review.since,
            );
            let info = self.claude_info(&id, &[detail.working_folder.clone()]);
            row.branch = side_branch(info.branch);
            row.model = info.model;
            row.summary = detail.summary.as_deref().map(|t| one_line(t, 200));
            row.link = session_link(&key, Some(&review.host));
            rows.push(row);
        }
        if let Some(file) = &self.review_file {
            if self.reviews != self.saved_reviews {
                let result = (|| -> std::io::Result<()> {
                    if let Some(dir) = file.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    write_atomic(file, &serde_json::to_vec(&self.reviews)?)
                })();
                match result {
                    Ok(()) => self.saved_reviews = self.reviews.clone(),
                    Err(_) => {
                        self.warnings.insert(SessionWarning::Saved);
                    }
                }
            }
        }
        rows
    }

    /// Branch, model and titles from the first transcript found in `folders`.
    fn claude_info(&mut self, id: &str, folders: &[Option<String>]) -> TranscriptInfo {
        for folder in folders.iter().flatten() {
            let file = ClaudeTranscriptReader::file(id, folder, &self.paths.home);
            if let Some(info) = self.transcripts.info(&file) {
                return info;
            }
        }
        TranscriptInfo::default()
    }

    /// Claude Code started by anything other than Claude Desktop: a terminal, an editor or another app.
    /// It has no page to open, so the row only reports.
    fn claude_elsewhere_row(&mut self, live: &Json, file: &Path, id: &str, pid: i64, entrypoint: &str, now: Time) -> Row {
        let since = ms_date(live.get("statusUpdatedAt")).or_else(|| modified(file)).unwrap_or(now);
        let state = match s(live, "status").as_deref() {
            Some("busy") => SessionState::Running,
            Some("waiting") => SessionState::needs(if s(live, "waitingFor").as_deref() == Some("input needed") {
                Reason::Question
            } else {
                Reason::Permission { tool: None }
            }),
            Some("idle") => SessionState::ready(),
            _ => SessionState::Unknown,
        };
        let cwd = s(live, "cwd");
        let info = self.claude_info(id, &[cwd.clone()]);
        // A question asked through a tool leaves the session marked busy.
        let state = if state == SessionState::Running && info.asking { SessionState::needs(Reason::Question) } else { state };
        let via = self.procs.as_ref().and_then(|t| t.launcher(pid as u32)).or_else(|| {
            match entrypoint {
                "cli" => Some("Terminal"),
                "claude-vscode" => Some("VS Code"),
                // Always named, so the panel knows the row has no app page to open.
                _ => Some("Claude Code"),
            }
            .map(str::to_string)
        });
        let usable = |t: &Option<String>| t.as_ref().map(|t| one_line(t, 200)).filter(|t| !t.is_empty());
        let named = s(live, "name").filter(|_| s(live, "nameSource").as_deref() == Some("user"));
        let custom = info.custom_title.clone().filter(|c| Some(c) != via.as_ref());
        let prompt = info.last_prompt.clone().filter(|p| !p.starts_with("Current time") && !p.starts_with('<'));
        let saved = usable(&info.ai_title).or_else(|| usable(&named)).or_else(|| usable(&custom)).or_else(|| usable(&prompt));
        // Apps like OpenMausBot work in folders named by an id, which says nothing to a person.
        let generated = cwd.as_deref().map(last_component).map_or(false, |f| {
            f.len() >= 20 && f.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        });
        let (name, folder) = if generated {
            let app = info.custom_title.clone().or_else(|| via.clone()).unwrap_or_else(|| "Claude Code".into());
            (saved.unwrap_or_else(|| format!("{app} session")), String::new())
        } else {
            (title(saved.as_deref(), cwd.as_deref()), project(cwd.as_deref()))
        };
        let key = SessionKey::new(AgentApp::Claude, id);
        let mut row = Row::new(key, name, folder, state, since);
        row.branch = side_branch(info.branch);
        row.model = info.model;
        row.via = via;
        row
    }

    #[allow(dead_code)]
    fn claude_branch(&mut self, id: &str, folders: &[Option<String>]) -> Option<String> {
        side_branch(self.claude_info(id, folders).branch)
    }

    /// The latest reset among limits still running. A limit resets within a week,
    /// so older files are skipped without being read.
    fn claude_limit(&mut self, files: &[PathBuf], now: Time) -> Option<Time> {
        let mut latest: Option<Time> = None;
        for file in files {
            let Some(m) = modified(file) else { continue };
            if now - m >= 7.0 * 86400.0 {
                continue;
            }
            if let Some(Reason::Limit { resets: Some(r) }) = self.claude_detail(file).and_then(|d| d.stopped) {
                if r > now {
                    latest = Some(latest.map_or(r, |l: f64| l.max(r)));
                }
            }
        }
        latest
    }

    /// The figures the Watcher mod for Claude saves each time Claude's usage moves.
    /// Read again only when the file changes.
    fn claude_usage_file(&mut self) -> Option<ClaudeUsage> {
        let found = self.paths.claude_usage.iter().find_map(|f| modified(f).map(|m| (f.clone(), m)));
        let Some((file, m)) = found else {
            self.claude_figures = None;
            return None;
        };
        if let Some((cached, usage)) = &self.claude_figures {
            if *cached == m {
                return Some(usage.clone());
            }
        }
        let Some(windows) = read_json(&file).and_then(|j| j.get("windows").and_then(Value::as_array).cloned()) else {
            return self.claude_figures.as_ref().map(|(_, u)| u.clone());
        };
        let mut usage = ClaudeUsage::default();
        for window in windows.iter().filter_map(Value::as_object) {
            let Some(percent) = window.get("percentUsed").and_then(Value::as_f64) else { continue };
            let resets = window.get("resetsAt").and_then(Value::as_str).and_then(iso_date);
            match window.get("kind").and_then(Value::as_str) {
                Some("five_hour") => usage.five_hour = Some(UsageWindow::new(percent, Some(300), resets)),
                Some("seven_day") => usage.weekly = Some(UsageWindow::new(percent, Some(10080), resets)),
                _ => continue,
            }
        }
        self.claude_figures = Some((m, usage.clone()));
        Some(usage)
    }

    fn claude_detail_files(&mut self) -> HashMap<String, PathBuf> {
        let mut found = HashMap::new();
        for root in self.paths.claude_details.clone() {
            if !self.exists(&root, SessionWarning::Claude) {
                continue;
            }
            let mut failed = false;
            let mut stack = vec![root];
            while let Some(dir) = stack.pop() {
                let entries = match std::fs::read_dir(&dir) {
                    Ok(e) => e,
                    Err(_) => {
                        failed = true;
                        continue;
                    }
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    match entry.file_type() {
                        Ok(ft) if ft.is_dir() => stack.push(path),
                        Ok(_) => {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            if name.starts_with("local_") && name.ends_with(".json") {
                                found.insert(name.trim_end_matches(".json").to_string(), path);
                            }
                        }
                        Err(_) => failed = true,
                    }
                }
            }
            if failed {
                self.warnings.insert(SessionWarning::Claude);
            }
        }
        found
    }

    fn claude_detail(&mut self, file: &Path) -> Option<ClaudeDetail> {
        let m = modified(file).unwrap_or(f64::MIN);
        if let Some((cached, detail)) = self.detail_cache.get(file) {
            if *cached == m {
                return Some(detail.clone());
            }
        }
        let Some(saved) = read_json(file) else {
            self.warnings.insert(SessionWarning::Claude);
            return self.detail_cache.get(file).map(|(_, d)| d.clone());
        };
        let post_turn = obj(&saved, "postTurnSummary");
        let summary = obj(&saved, "turnWrapUp")
            .and_then(|w| s(w, "description"))
            .or_else(|| post_turn.and_then(|p| s(p, "status_detail")));
        // The summary is written after the turn ends, so it can still describe an earlier message.
        let message_id = s(&saved, "lastAssistantUuid");
        let asks_user = post_turn.map_or(false, |p| truthy(p, "asks_user"))
            && message_id.as_ref().map_or(false, |m| !m.trim().is_empty())
            && s(&saved, "postTurnSummaryFor") == message_id;
        // The error is kept with the messages it belongs to. Once a later message exists, it's old.
        let error_rows: Vec<String> = obj(&saved, "errorRows")
            .and_then(|e| e.get("uuids"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let failed = s(&saved, "error").map_or(false, |e| !e.is_empty())
            && message_id.as_ref().map_or(false, |m| error_rows.contains(m));
        let plan_limit = obj(&saved, "priorErrorMark").and_then(|p| obj(p, "planLimit"));
        let stopped = if !failed {
            None
        } else {
            Some(plan_limit.map_or(Reason::Error, |p| Reason::Limit { resets: ms_date(p.get("resetsAt")) }))
        };
        let detail = ClaudeDetail {
            title: s(&saved, "title"),
            summary,
            folder: s(&saved, "originCwd").or_else(|| s(&saved, "cwd")),
            working_folder: s(&saved, "cwd"),
            archived: saved.get("isArchived").and_then(Value::as_bool).unwrap_or(false),
            asks_user,
            last_activity: ms_date(saved.get("lastActivityAt")),
            stopped,
        };
        self.detail_cache.insert(file.to_path_buf(), (m, detail.clone()));
        Some(detail)
    }

    // MARK: Codex

    /// Try the newest compatible schema first. Old databases can remain after an upgrade.
    fn local_threads(&mut self, now: Time) -> Vec<Thread> {
        let desktop = self.tracking.tracks(Source::CodexDesktop);
        let terminal = self.tracking.tracks(Source::CodexTerminal);
        // Terminal sessions are never archived, so only recent ones count.
        if !desktop && !terminal {
            return vec![];
        }
        let cutoff = (now - RECENT_WINDOW) as i64;
        let root = self.home(".codex");
        let files = self.contents(&root, SessionWarning::Codex);
        let version = regex_lite::Regex::new(r"^state_([0-9]+)\.sqlite$").unwrap();
        let mut candidates: Vec<(u64, PathBuf)> = files
            .iter()
            .filter_map(|url| {
                let name = url.file_name()?.to_string_lossy().into_owned();
                if name == "state.sqlite" {
                    return Some((0, url.clone()));
                }
                let v = version.captures(&name)?.get(1)?.as_str().parse().ok()?;
                Some((v, url.clone()))
            })
            .collect();
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        if candidates.is_empty() && (self.saw_local || files.iter().any(|f| f.file_name().map_or(false, |n| n == "sessions"))) {
            self.warnings.insert(SessionWarning::Codex);
        }
        let mut catalog: Vec<Thread> = Vec::new();
        for (index, (_, url)) in candidates.iter().enumerate() {
            let result = (|| -> rusqlite::Result<Option<Vec<Thread>>> {
                let cols = columns(url, "threads")?;
                if !["id", "rollout_path", "source", "archived"].iter().all(|c| cols.contains(*c)) {
                    return Ok(None);
                }
                let mut parts = Vec::new();
                if desktop {
                    parts.push("source = 'vscode'".to_string());
                }
                if terminal && cols.contains("updated_at") {
                    parts.push(format!("(source IN ('cli', 'exec') AND updated_at >= {cutoff})"));
                }
                if parts.is_empty() {
                    return Ok(Some(vec![]));
                }
                let filter = parts.join(" OR ");
                let optional: Vec<&str> = ["name", "title", "cwd", "git_branch", "model"]
                    .iter()
                    .map(|c| if cols.contains(*c) { *c } else { "NULL" })
                    .collect();
                let mut threads = Vec::new();
                let mut bad = false;
                query(
                    url,
                    &format!("SELECT id, rollout_path, {}, source FROM threads WHERE archived = 0 AND ({filter})", optional.join(", ")),
                    |q| {
                        let Some(id) = q.text(0).filter(|i| !i.is_empty()) else {
                            bad = true;
                            return;
                        };
                        let name = q.text(2).filter(|n| !n.is_empty()).or_else(|| q.text(3));
                        let source = q.text(7).unwrap_or_default();
                        threads.push(Thread { id, name, folder: q.text(4), path: q.text(1), branch: q.text(5), model: q.text(6), source });
                    },
                )?;
                if bad {
                    self.warnings.insert(SessionWarning::Codex);
                }
                Ok(Some(threads))
            })();
            match result {
                Ok(Some(threads)) => {
                    self.saw_local = true;
                    if index == 0 {
                        return threads;
                    }
                    catalog = threads;
                    break;
                }
                Ok(None) | Err(_) => {
                    self.warnings.insert(SessionWarning::Codex);
                }
            }
        }
        // An older database can still provide titles, but misses work started since
        // the upgrade. Prefer live rollouts with matching desktop session metadata.
        if !self.warnings.contains(&SessionWarning::Codex) || !desktop {
            return vec![];
        }
        let recent = CodexRollout::recent(&root.join("sessions"), now - RECENT_WINDOW);
        if recent.is_empty() {
            return catalog;
        }
        self.saw_local = true;
        self.warnings.remove(&SessionWarning::Codex);
        self.warnings.insert(SessionWarning::CodexFallback);
        let mut names: HashMap<String, String> = HashMap::new();
        for t in &catalog {
            if let Some(n) = &t.name {
                names.entry(t.id.clone()).or_insert(n.clone());
            }
        }
        let ids: HashSet<String> = recent.iter().map(|r| r.id.clone()).collect();
        let mut out: Vec<Thread> = recent
            .into_iter()
            .map(|r| Thread {
                name: names.get(&r.id).cloned(),
                folder: r.folder,
                path: Some(r.url.to_string_lossy().into_owned()),
                branch: None,
                source: "vscode".into(),
                model: None,
                id: r.id,
            })
            .collect();
        out.extend(catalog.into_iter().filter(|t| !ids.contains(&t.id)));
        out
    }

    fn codex_rows(&mut self, now: Time) -> Vec<Row> {
        let threads = self.local_threads(now);
        let imported = self.imported_threads();
        let mut logs = HashSet::new();
        let mut rows = Vec::new();
        let mut usage: Option<CodexUsage> = None;
        // Finish the SQLite read before touching any log files.
        for thread in threads.into_iter().filter(|t| !imported.contains(&t.id)) {
            let Some(path) = thread.path.as_ref().filter(|p| Path::new(p).is_absolute()) else {
                self.warnings.insert(SessionWarning::CodexLog);
                continue;
            };
            let log = PathBuf::from(path);
            logs.insert(log.clone());
            let (turn, modified) = match self.log_reader.last_turn(&log) {
                Ok(found) => found,
                Err(_) => {
                    self.warnings.insert(SessionWarning::CodexLog);
                    continue;
                }
            };
            // Usage is per account, so the most recently recorded figure wins.
            if let Some(found) = self.log_reader.usage(&log) {
                if found.recorded_at > usage.as_ref().map_or(f64::MIN, |u| u.recorded_at) {
                    usage = Some(found);
                }
            }
            let (since, state, summary) = match turn {
                Some(Turn::Started(at)) => {
                    (at, if now - modified < 30.0 * 60.0 { SessionState::Running } else { SessionState::Unknown }, None)
                }
                Some(Turn::Completed(at, message)) => (at, SessionState::ready(), message),
                Some(Turn::Aborted(at)) => (at, SessionState::stopped(), None),
                None => {
                    self.warnings.insert(SessionWarning::CodexLog);
                    continue;
                }
            };
            let key = SessionKey::new(AgentApp::Codex, &thread.id);
            let branch = match thread.branch.clone() {
                Some(b) => Some(b),
                None => self.codex_branch(&log),
            };
            let mut row = Row::new(key.clone(), title(thread.name.as_deref(), thread.folder.as_deref()), project(thread.folder.as_deref()), state, since);
            row.branch = side_branch(branch);
            row.summary = summary;
            row.model = thread.model.clone().filter(|m| !m.is_empty());
            match thread.source.as_str() {
                "vscode" => row.link = session_link(&key, None),
                "exec" => row.via = Some("codex exec".into()),
                _ => row.via = Some("Terminal".into()),
            }
            rows.push(row);
        }
        if rows.is_empty() && self.warnings.remove(&SessionWarning::CodexFallback) {
            self.warnings.insert(SessionWarning::Codex);
        }
        self.log_reader.retain(&logs);
        self.codex_branches.retain(|k, _| logs.contains(k));
        self.codex_usage = usage;
        rows
    }

    /// Codex notes the branch once, on the log's first line, so a log is read for it once.
    fn codex_branch(&mut self, log: &Path) -> Option<String> {
        if let Some(known) = self.codex_branches.get(log) {
            return known.clone();
        }
        let found = CodexRollout::branch(log)?;
        self.codex_branches.insert(log.to_path_buf(), found.clone());
        found
    }

    /// Codex chats without a local folder. They run in the cloud, so only Codex's own catalog lists them.
    /// Ordinary ChatGPT chats are in the same catalog and are left out.
    fn codex_cloud_rows(&mut self, now: Time) -> Vec<Row> {
        let catalog = ".codex/sqlite/codex.db";
        // Codex saves an entry that lasts four hours when a turn starts, and leaves it there afterwards.
        // Only the chat and the time are read, since the entry also holds a private token.
        let lifetime = 4.0 * 3600.0;
        let mut turns: HashMap<String, Time> = HashMap::new();
        let settings_readable = self.read(
            ".codex/.codex-global-state.sqlite",
            "SELECT json_extract(entry.key, '$[1]'), json_extract(entry.value, '$.expiresAtMs') \
             FROM settings, json_each(settings.value) AS entry \
             WHERE settings.key = 'chatgpt-conversation-resume-tokens-v1'",
            |q| {
                let expires = q.double(1) / 1000.0;
                let Some(id) = q.text(0) else { return };
                if expires <= now {
                    return;
                }
                let start = expires - lifetime;
                let e = turns.entry(id).or_insert(f64::MIN);
                *e = e.max(start);
            },
        );
        if settings_readable {
            self.saw_cloud_settings = true;
        } else if self.saw_cloud_settings {
            self.warnings.insert(SessionWarning::Cloud);
        }
        // Codex also notes working chats when it quits, but can leave old notes behind.
        let mut active: Vec<(String, Time)> = Vec::new();
        self.read(catalog, "SELECT thread_id, observed_at_ms FROM active_chat_turns", |q| {
            let seen = q.double(1) / 1000.0;
            if let Some(id) = q.text(0) {
                if now - seen < 2.0 * 3600.0 {
                    active.push((id, seen));
                }
            }
        });
        let row = |id: &str, name: Option<&str>, state: SessionState, since: Time| {
            let mut r = Row::new(SessionKey::new(AgentApp::Codex, id), title(name, None), "No repo", state, since);
            r.link = codex_cloud_link(id);
            r
        };
        let mut rows = Vec::new();
        let mut listed: HashSet<String> = HashSet::new();
        let activity_incomplete = self.warnings.contains(&SessionWarning::Cloud);
        let fields = columns(&self.home(catalog), "local_thread_catalog").ok();
        let display_title = if fields.map_or(false, |f| f.contains("display_title")) { "display_title" } else { "NULL" };
        let mut bad = false;
        // No limit here: a chat that just started again is still listed under its previous turn's time.
        let readable = self.read(
            catalog,
            &format!(
                "SELECT thread_id, {display_title}, source_updated_at, \
                 source_kind = 'chatgpt' AND conversation_origin = 'tpp' AND missing_candidate = 0 \
                 FROM local_thread_catalog"
            ),
            |q| {
                let Some(id) = q.text(0) else { return };
                listed.insert(id.clone());
                if q.int(3) != 1 {
                    return;
                }
                if !q.is_number(2) {
                    bad = true;
                    return;
                }
                let saved = q.double(2);
                // The chat is saved again when the turn ends.
                let started = turns
                    .get(&id)
                    .copied()
                    .filter(|t| *t > saved)
                    .or_else(|| active.iter().find(|(k, _)| k.ends_with(&id)).map(|(_, v)| *v));
                let idle = if activity_incomplete { SessionState::Unknown } else { SessionState::ready() };
                let title = q.text(1);
                rows.push(row(&id, title.as_deref(), if started.is_none() { idle } else { SessionState::Running }, started.unwrap_or(saved)));
            },
        );
        if bad {
            self.warnings.insert(SessionWarning::Cloud);
        }
        // Codex lists a new chat, with its title, only when its first turn ends.
        // An empty list means it couldn't be read, so nothing can be called new.
        if readable {
            self.saw_cloud = true;
        } else if self.saw_cloud || !turns.is_empty() {
            self.warnings.insert(SessionWarning::Cloud);
        }
        if readable && !listed.is_empty() {
            for (id, started) in &turns {
                if !listed.contains(id) {
                    rows.push(row(id, Some("New Codex chat"), SessionState::Running, *started));
                }
            }
        }
        rows
    }

    // MARK: Cursor and Google Antigravity

    fn catalog(&mut self, app: AgentApp, file: PathBuf, warning: SessionWarning, load: impl FnOnce(&mut Self, &Path) -> Result<Vec<Row>, ()>) -> Vec<Row> {
        if !self.exists(&file, warning) {
            if self.seen_catalogs.contains(&app) {
                self.warnings.insert(warning);
            }
            return vec![];
        }
        match load(self, &file) {
            Ok(rows) => {
                self.seen_catalogs.insert(app);
                rows
            }
            Err(()) => {
                self.warnings.insert(warning);
                vec![]
            }
        }
    }

    fn cursor_rows(&mut self, now: Time) -> Vec<Row> {
        let file = self.paths.cursor_catalog.clone();
        self.catalog(AgentApp::Cursor, file, SessionWarning::Cursor, |me, file| {
            let cutoff = ((now - RECENT_WINDOW) * 1000.0) as i64;
            let headers = columns(file, "composerHeaders").map_err(|_| ())?;
            if !headers.contains("value") {
                return Err(());
            }
            // Only interpolate known field names. Cursor duplicates some of these
            // fields in the header JSON. Keep the fast column path when possible.
            let field = |name: &str, alternate: &str| -> String {
                if headers.contains(name) {
                    format!("h.{name}")
                } else if headers.contains(alternate) {
                    format!("h.{alternate}")
                } else {
                    format!("CASE WHEN json_valid(h.value) THEN json_extract(h.value, '$.{name}') END")
                }
            };
            let composer = field("composerId", "composer_id");
            let updated = field("lastUpdatedAt", "last_updated_at");
            let created = field("createdAt", "created_at");
            let archived = field("isArchived", "is_archived");
            let child = field("isSubagent", "is_subagent");
            // Use the small header table first. Look up only recent composer statuses by key.
            let has_details = columns(file, "cursorDiskKV").map_err(|_| ())?.is_superset(&["key".to_string(), "value".to_string()].into_iter().collect());
            let status = if has_details {
                format!(
                    "(SELECT CASE WHEN json_valid(d.value) THEN json_extract(d.value, '$.status') END \
                     FROM cursorDiskKV d WHERE d.key = 'composerData:' || ({composer}))"
                )
            } else {
                "NULL".into()
            };
            let mut rows = Vec::new();
            let mut warn = false;
            let sql = format!(
                "SELECT {composer}, coalesce({updated}, {created}) AS activityTime, h.value, {status}, {archived}, {child} \
                 FROM composerHeaders h \
                 WHERE ({archived}) IS NOT 1 AND ({child}) IS NOT 1 \
                   AND (activityTime >= {cutoff} OR activityTime IS NULL)"
            );
            query(file, &sql, |q| {
                // Missing filters are not proof that this is a visible parent.
                let header = (|| {
                    if q.text(4).as_deref() != Some("0") || q.text(5).as_deref() != Some("0") || !q.is_number(1) {
                        return None;
                    }
                    let id = q.text(0).filter(|i| !i.is_empty())?;
                    let raw = q.text(2)?;
                    match serde_json::from_str::<Value>(&raw).ok()? {
                        Value::Object(h) => Some((id, h)),
                        _ => None,
                    }
                })();
                let Some((id, header)) = header else {
                    warn = true;
                    return;
                };
                if truthy(&header, "isArchived") || truthy(&header, "isSubagent") || truthy(&header, "isDraft")
                    || truthy(&header, "isProject") || truthy(&header, "isBestOfNSubcomposer")
                    || header.get("subagentInfo").map_or(false, Value::is_object)
                    || s(&header, "unifiedMode").as_deref() == Some("chat")
                {
                    return;
                }
                let since = q.double(1) / 1000.0;
                let state = if truthy(&header, "hasBlockingPendingActions") {
                    SessionState::needs(Reason::Decision)
                } else if truthy(&header, "hasPendingPlan") {
                    SessionState::needs(Reason::Plan)
                } else {
                    match q.text(3).or_else(|| s(&header, "status")).as_deref() {
                        Some("generating") => active_state(since, now),
                        Some("aborted" | "cancelled") => SessionState::stopped(),
                        Some("completed") => SessionState::ready(),
                        Some("error" | "failed") => SessionState::needs(Reason::Error),
                        Some("none") | None => {
                            if let Some(started) = ms_date(header.get("unfinishedRunAt")) {
                                active_state(started, now)
                            } else if truthy(&header, "hasUnreadMessages") {
                                SessionState::ready()
                            } else {
                                if !has_details {
                                    warn = true;
                                }
                                return;
                            }
                        }
                        Some(_) => SessionState::Unknown,
                    }
                };
                let workspace = obj(&header, "workspaceIdentifier");
                let uri = workspace.and_then(|w| obj(w, "uri").or_else(|| obj(w, "configPath")));
                let folder = uri.and_then(|u| s(u, "fsPath").or_else(|| s(u, "path")));
                let cloud_id = obj(&header, "createdFromBackgroundAgent").and_then(|b| s(b, "bcId"));
                let key = SessionKey::new(AgentApp::Cursor, &id);
                let mut row = Row::new(key.clone(), title(s(&header, "name").as_deref(), folder.as_deref()), project(folder.as_deref()), state, since);
                row.branch = side_branch(cursor_branch(&header));
                row.link = session_link(&key, cloud_id.as_deref());
                rows.push(row);
            })
            .map_err(|_| ())?;
            if warn {
                me.warnings.insert(SessionWarning::Cursor);
            }
            Ok(rows)
        })
    }

    fn antigravity_rows(&mut self, now: Time) -> Vec<Row> {
        let file = self.home(".gemini/antigravity/conversation_summaries.db");
        self.catalog(AgentApp::Antigravity, file, SessionWarning::Antigravity, |me, file| {
            let names = columns(file, "conversation_summaries").map_err(|_| ())?;
            let optional: Vec<&str> = ["title", "workspace_uris", "killed", "not_fully_idle"]
                .iter()
                .map(|c| if names.contains(*c) { *c } else { "NULL" })
                .collect();
            let mut filters = vec!["1".to_string()];
            if names.contains("parent_conversation_id") {
                filters.push("coalesce(parent_conversation_id, '') = ''".into());
            }
            for flag in ["nesting_depth", "archived", "is_archived"] {
                if names.contains(flag) {
                    filters.push(format!("coalesce({flag}, 0) = 0"));
                }
            }
            let mut rows = Vec::new();
            let mut warn = false;
            let sql = format!(
                "SELECT conversation_id, status, \
                   CASE WHEN typeof(last_modified_time) IN ('integer', 'real') THEN last_modified_time \
                        ELSE (julianday(last_modified_time) - 2440587.5) * 86400 END, \
                   {} \
                 FROM conversation_summaries WHERE {}",
                optional.join(", "),
                filters.join(" AND ")
            );
            query(file, &sql, |q| {
                let Some(id) = q.text(0).filter(|i| !i.is_empty()) else {
                    warn = true;
                    return;
                };
                if q.is_null(2) {
                    warn = true;
                    return;
                }
                let time = q.double(2);
                let since = if time > 1e11 { time / 1000.0 } else { time };
                if now - since > RECENT_WINDOW {
                    return;
                }
                let state = if q.int(5) != 0 {
                    SessionState::stopped()
                } else {
                    match q.text(1).as_deref() {
                        Some("CASCADE_RUN_STATUS_RUNNING") => active_state(since, now),
                        Some("CASCADE_RUN_STATUS_WAITING_FOR_USER") => SessionState::needs(Reason::Decision),
                        Some("CASCADE_RUN_STATUS_IDLE") => {
                            if q.int(6) == 0 { SessionState::ready() } else { SessionState::Unknown }
                        }
                        Some("CASCADE_RUN_STATUS_ERROR") => SessionState::needs(Reason::Error),
                        _ => SessionState::Unknown,
                    }
                };
                let uris: Option<Vec<String>> = q.text(4).and_then(|t| serde_json::from_str(&t).ok());
                let folder = uris.and_then(|u| u.first().and_then(|f| file_uri_path(f)));
                let title_text = q.text(3);
                rows.push(Row::new(SessionKey::new(AgentApp::Antigravity, &id), title(title_text.as_deref(), folder.as_deref()), project(folder.as_deref()), state, since));
            })
            .map_err(|_| ())?;
            if warn {
                me.warnings.insert(SessionWarning::Antigravity);
            }
            Ok(rows)
        })
    }

    fn read(&mut self, path: &str, sql: &str, each: impl FnMut(&Q)) -> bool {
        let url = self.home(path);
        if !self.exists(&url, SessionWarning::Cloud) {
            return false;
        }
        match query(&url, sql, each) {
            Ok(()) => true,
            Err(_) => {
                self.warnings.insert(SessionWarning::Cloud);
                false
            }
        }
    }

    /// Threads Codex copied from Claude. The Claude session already has its own row.
    fn imported_threads(&mut self) -> HashSet<String> {
        fn collect(value: &Value, ids: &mut HashSet<String>) {
            match value {
                Value::Object(o) => {
                    if let Some(id) = o.get("imported_thread_id").and_then(Value::as_str) {
                        ids.insert(id.to_string());
                    }
                    o.values().for_each(|v| collect(v, ids));
                }
                Value::Array(a) => a.iter().for_each(|v| collect(v, ids)),
                _ => {}
            }
        }
        let mut ids = HashSet::new();
        let file = self.home(".codex/external_agent_session_imports.json");
        if self.exists(&file, SessionWarning::Codex) {
            match std::fs::read(&file).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()) {
                Some(v) => collect(&v, &mut ids),
                None => {
                    self.warnings.insert(SessionWarning::Codex);
                }
            }
        }
        ids
    }

    // A missing optional app is normal. Access failures should be visible.
    fn exists(&mut self, url: &Path, warning: SessionWarning) -> bool {
        match std::fs::metadata(url) {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.kind() == std::io::ErrorKind::NotADirectory => false,
            Err(_) => {
                self.warnings.insert(warning);
                false
            }
        }
    }

    fn contents(&mut self, folder: &Path, warning: SessionWarning) -> Vec<PathBuf> {
        match std::fs::read_dir(folder) {
            Ok(entries) => entries.flatten().map(|e| e.path()).collect(),
            Err(_) => {
                if self.exists(folder, warning) {
                    self.warnings.insert(warning);
                }
                vec![]
            }
        }
    }
}

fn cursor_branch(header: &Json) -> Option<String> {
    if let Some(active) = obj(header, "activeBranch").and_then(|b| s(b, "branchName")) {
        return Some(active);
    }
    let tracked = header
        .get("trackedGitRepos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("branches").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_object)
        .fold(None::<&Json>, |best, b| {
            let at = |x: &Json| x.get("lastInteractionAt").and_then(Value::as_f64).unwrap_or(0.0);
            match best {
                Some(cur) if at(cur) >= at(b) => Some(cur),
                _ => Some(b),
            }
        });
    tracked
        .and_then(|t| s(t, "branchName"))
        .or_else(|| s(header, "committedToBranch"))
        .or_else(|| s(header, "createdOnBranch"))
}

fn active_state(since: Time, now: Time) -> SessionState {
    if now - since < 30.0 * 60.0 { SessionState::Running } else { SessionState::Unknown }
}

/// The link that opens one session in its own app.
pub fn session_link(key: &SessionKey, host_session_id: Option<&str>) -> Option<String> {
    match key.app {
        AgentApp::Claude => {
            let host = host_session_id?;
            let rest = host.strip_prefix("local_")?;
            let valid = (1..=64).contains(&rest.len()) && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            valid.then(|| format!("claude://claude.ai/epitaxy/{host}"))
        }
        AgentApp::Codex => is_uuid(&key.id).then(|| format!("codex://threads/{}", key.id)),
        AgentApp::Cursor => {
            let host = host_session_id?;
            let rest = host.strip_prefix("bc-")?;
            is_uuid(rest).then(|| format!("cursor://anysphere.cursor-deeplink/background-agent?bcId={host}"))
        }
        AgentApp::Antigravity | AgentApp::Other => None,
    }
}

/// The Codex app opens its cloud chats from their web address.
pub fn codex_cloud_link(id: &str) -> Option<String> {
    is_uuid(id).then(|| format!("https://chatgpt.com/c/{id}"))
}
