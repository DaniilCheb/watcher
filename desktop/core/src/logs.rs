//! Codex event logs, Claude transcripts and Codex rollout headers.
//! A port of `CodexLog.swift`, `ClaudeTranscript.swift` and `CodexRollout.swift`.

use crate::model::Time;
use crate::usage::{CodexUsage, UsageWindow};
use crate::util::{find, iso_date, is_uuid, one_line, read_lines_backwards};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

// MARK: Codex logs

#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    Started(Time),
    Completed(Time, Option<String>),
    Aborted(Time),
}

enum Event {
    Turn(Turn),
    Usage(CodexUsage),
}

#[derive(Clone, PartialEq)]
struct Stamp {
    size: u64,
    inode: u64,
    modified: Time,
}

struct Entry {
    stamp: Stamp,
    turn: Option<Turn>,
    usage: Option<CodexUsage>,
}

/// Cache only the latest status, short summary and usage. Never retain full logs or prompts.
#[derive(Default)]
pub struct CodexLogReader {
    cache: HashMap<PathBuf, Entry>,
}

fn inode(meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

fn time_of(meta: &std::fs::Metadata) -> Option<Time> {
    meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs_f64())
}

const TURN_TYPES: [&str; 3] = ["task_started", "task_complete", "turn_aborted"];

impl CodexLogReader {
    pub fn retain(&mut self, logs: &HashSet<PathBuf>) {
        self.cache.retain(|k, _| logs.contains(k));
    }

    pub fn last_turn(&mut self, url: &Path) -> io::Result<(Option<Turn>, Time)> {
        let meta = std::fs::symlink_metadata(url)?;
        if !meta.file_type().is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        let modified = time_of(&meta).ok_or_else(|| io::Error::other("no time"))?;
        let stamp = Stamp { size: meta.len(), inode: inode(&meta), modified };
        if let Some(entry) = self.cache.get(url) {
            if entry.stamp == stamp {
                return Ok((entry.turn.clone(), modified));
            }
        }
        let mut file = File::open(url)?;
        let (turn, usage) = Self::scan(&mut file, stamp.size)?;
        self.cache.insert(url.to_path_buf(), Entry { stamp, turn: turn.clone(), usage });
        Ok((turn, modified))
    }

    /// The newest usage in the latest turn of a log already read by `last_turn`.
    pub fn usage(&self, url: &Path) -> Option<CodexUsage> {
        self.cache.get(url).and_then(|e| e.usage.clone())
    }

    /// Stop at the latest turn's start: older usage is already superseded.
    fn scan(file: &mut File, size: u64) -> io::Result<(Option<Turn>, Option<CodexUsage>)> {
        let mut turn: Option<Turn> = None;
        let mut usage: Option<CodexUsage> = None;
        read_lines_backwards(file, size, u64::MAX, |line| {
            match decode(line)? {
                Some(Event::Turn(found)) => {
                    if turn.is_some() {
                        return Ok(false);
                    }
                    let started = matches!(found, Turn::Started(_));
                    turn = Some(found);
                    if usage.is_some() || started {
                        return Ok(false);
                    }
                }
                Some(Event::Usage(found)) => {
                    if usage.is_none() {
                        usage = Some(found);
                    }
                    if turn.is_some() {
                        return Ok(false);
                    }
                }
                None => {}
            }
            Ok(true)
        })?;
        Ok((turn, usage))
    }
}

fn decode(line: &[u8]) -> io::Result<Option<Event>> {
    let markers = TURN_TYPES.iter().chain(["rate_limits"].iter());
    if !markers.into_iter().any(|m| find(line, m.as_bytes())) {
        return Ok(None);
    }
    // Ignore an incomplete write and try again after the file changes.
    let Ok(Value::Object(event)) = serde_json::from_slice::<Value>(line) else { return Ok(None) };
    if event.get("type").and_then(Value::as_str) != Some("event_msg") {
        return Ok(None);
    }
    let Some(payload) = event.get("payload").and_then(Value::as_object) else { return Ok(None) };
    let Some(kind) = payload.get("type").and_then(Value::as_str) else { return Ok(None) };
    let date = || event.get("timestamp").and_then(Value::as_str).and_then(iso_date);
    if kind == "token_count" {
        // Codex also writes token counts without usage.
        let Some(limits) = payload.get("rate_limits").and_then(Value::as_object) else { return Ok(None) };
        let Some(primary) = window(limits.get("primary")) else { return Ok(None) };
        let Some(at) = date() else { return Ok(None) };
        return Ok(Some(Event::Usage(CodexUsage {
            primary,
            secondary: window(limits.get("secondary")),
            limit_reached: limits.get("rate_limit_reached_type").map_or(false, Value::is_string),
            recorded_at: at,
        })));
    }
    if !TURN_TYPES.contains(&kind) {
        return Ok(None);
    }
    let at = date().ok_or_else(|| io::Error::other("bad timestamp"))?;
    Ok(Some(Event::Turn(match kind {
        "task_started" => Turn::Started(at),
        "task_complete" => {
            Turn::Completed(at, payload.get("last_agent_message").and_then(Value::as_str).map(|m| one_line(m, 200)))
        }
        _ => Turn::Aborted(at),
    })))
}

fn window(value: Option<&Value>) -> Option<UsageWindow> {
    let w = value?.as_object()?;
    let used = w.get("used_percent")?.as_f64()?;
    Some(UsageWindow::new(
        used,
        w.get("window_minutes").and_then(Value::as_f64).map(|m| m as i64),
        w.get("resets_at").and_then(Value::as_f64),
    ))
}

// MARK: Claude transcripts

/// What Watcher keeps from a transcript. Never whole messages: titles are cut to one line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranscriptInfo {
    pub branch: Option<String>,
    /// The model on the latest reply.
    pub model: Option<String>,
    /// The title Claude wrote for the session.
    pub ai_title: Option<String>,
    /// A title the user or the launching app set.
    pub custom_title: Option<String>,
    /// The latest prompt, as one short line.
    pub last_prompt: Option<String>,
    /// The latest message is a question to the person that hasn't been answered yet.
    /// Claude keeps such a session marked busy, so only the transcript shows it.
    pub asking: bool,
}

impl TranscriptInfo {
    fn complete(&self) -> bool {
        // Claude's own title wins, so with it nothing older is needed.
        self.branch.is_some() && self.model.is_some() && (self.ai_title.is_some() || (self.custom_title.is_some() && self.last_prompt.is_some()))
    }

    fn or(self, known: &TranscriptInfo) -> TranscriptInfo {
        TranscriptInfo {
            branch: self.branch.or_else(|| known.branch.clone()),
            model: self.model.or_else(|| known.model.clone()),
            ai_title: self.ai_title.or_else(|| known.ai_title.clone()),
            custom_title: self.custom_title.or_else(|| known.custom_title.clone()),
            last_prompt: self.last_prompt.or_else(|| known.last_prompt.clone()),
            // Always from the newest read: an old question that was answered must not come back.
            asking: self.asking,
        }
    }
}

/// A reply that calls a tool whose job is to ask the person something: Claude Code's own
/// question tool, or an app's ask-the-user tool (OpenMausBot and others name theirs `ask_user`).
fn asks_person(line: &serde_json::Map<String, Value>) -> bool {
    let Some(blocks) = line.get("message").and_then(|m| m.get("content")).and_then(Value::as_array) else { return false };
    blocks.iter().any(|b| {
        b.get("type").and_then(Value::as_str) == Some("tool_use")
            && b.get("name").and_then(Value::as_str).map_or(false, |n| {
                n == "AskUserQuestion" || n == "ask_user" || n.ends_with("__ask_user") || n.ends_with("__AskUserQuestion")
            })
    })
}

struct TranscriptEntry {
    size: u64,
    modified: Time,
    info: TranscriptInfo,
}

/// Reads the branch, model and title lines of a transcript. Never keeps messages.
#[derive(Default)]
pub struct ClaudeTranscriptReader {
    cache: HashMap<PathBuf, TranscriptEntry>,
}

impl ClaudeTranscriptReader {
    // Almost every line has a branch, so this only bounds the odd transcript without one.
    const LIMIT: u64 = 8 * 1024 * 1024;

    /// The branch on the latest complete line, or the last one found if the file can't be read now.
    pub fn branch(&mut self, url: &Path) -> Option<String> {
        self.info(url).and_then(|i| i.branch)
    }

    /// The newest of each field, falling back to what an earlier read found.
    pub fn info(&mut self, url: &Path) -> Option<TranscriptInfo> {
        let known = self.cache.get(url).map(|e| e.info.clone());
        let Ok(meta) = std::fs::metadata(url) else { return known };
        let Some(modified) = time_of(&meta) else { return known };
        let size = meta.len();
        if let Some(e) = self.cache.get(url) {
            if e.size == size && e.modified == modified {
                return Some(e.info.clone());
            }
        }
        let Ok(mut file) = File::open(url) else { return known };
        let mut info = TranscriptInfo::default();
        // Only the newest message says whether a question is open.
        let mut latest_seen = false;
        let result = read_lines_backwards(&mut file, size, Self::LIMIT, |data| {
            let message = !latest_seen && (find(data, br#""type":"assistant""#) || find(data, br#""type":"user""#));
            let wanted = message
                || (info.branch.is_none() && find(data, br#""gitBranch""#))
                || (info.model.is_none() && find(data, br#""model""#))
                || (info.ai_title.is_none() && find(data, br#""aiTitle""#))
                || (info.custom_title.is_none() && find(data, br#""customTitle""#))
                || (info.last_prompt.is_none() && find(data, br#""lastPrompt""#));
            if !wanted {
                return Ok(true);
            }
            let Ok(Value::Object(line)) = serde_json::from_slice::<Value>(data) else { return Ok(true) };
            if line.get("isSidechain").and_then(Value::as_bool) == Some(true) {
                return Ok(true);
            }
            let text = |key: &str| line.get(key).and_then(Value::as_str).map(str::to_string);
            let kind = line.get("type").and_then(Value::as_str);
            if !latest_seen && matches!(kind, Some("assistant" | "user")) {
                latest_seen = true;
                info.asking = kind == Some("assistant") && asks_person(&line);
            }
            if info.branch.is_none() {
                info.branch = text("gitBranch");
            }
            if info.model.is_none() && line.get("type").and_then(Value::as_str) == Some("assistant") {
                info.model = line
                    .get("message")
                    .and_then(|m| m.get("model"))
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty() && !m.starts_with('<'))
                    .map(str::to_string);
            }
            let short = |t: Option<String>| t.map(|t| one_line(&t, 200)).filter(|t| !t.is_empty());
            if info.ai_title.is_none() {
                info.ai_title = short(text("aiTitle"));
            }
            if info.custom_title.is_none() {
                info.custom_title = short(text("customTitle"));
            }
            if info.last_prompt.is_none() {
                info.last_prompt = short(text("lastPrompt"));
            }
            Ok(!(latest_seen && info.complete()))
        });
        if result.is_err() {
            return known;
        }
        let info = match &known {
            Some(k) => info.or(k),
            None => info,
        };
        self.cache.insert(url.to_path_buf(), TranscriptEntry { size, modified, info: info.clone() });
        Some(info)
    }

    pub fn retain(&mut self, files: &HashSet<PathBuf>) {
        self.cache.retain(|k, _| files.contains(k));
    }

    /// Claude names a project's folder after its path, with a dash for everything but plain letters and digits.
    pub fn file(id: &str, folder: &str, home: &Path) -> PathBuf {
        let name: String = folder
            .encode_utf16()
            .map(|unit| if unit < 128 && (unit as u8).is_ascii_alphanumeric() { unit as u8 as char } else { '-' })
            .collect();
        home.join(".claude").join("projects").join(name).join(format!("{id}.jsonl"))
    }
}

// MARK: Codex rollouts

/// Discovery only when Codex's current SQLite index is unavailable.
pub struct CodexRollout {
    pub id: String,
    pub folder: Option<String>,
    pub url: PathBuf,
}

struct Header {
    kind: String,
    id: String,
    source: String,
    cwd: Option<String>,
    branch: Option<String>,
}

impl CodexRollout {
    pub fn recent(directory: &Path, cutoff: Time) -> Vec<CodexRollout> {
        // Sessions can resume months after their creation date. Filter by file
        // modification time, not the date in the directory name.
        let mut candidates: Vec<(PathBuf, Time)> = Vec::new();
        let mut stack = vec![directory.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(ft) = entry.file_type() else { continue };
                let path = entry.path();
                if ft.is_dir() {
                    stack.push(path);
                    continue;
                }
                if !ft.is_file() || !name.ends_with(".jsonl") || !name.starts_with("rollout-") {
                    continue;
                }
                let Some(modified) = entry.metadata().ok().as_ref().and_then(time_of) else { continue };
                if modified >= cutoff {
                    candidates.push((path, modified));
                }
            }
        }
        candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let mut seen = HashSet::new();
        candidates
            .into_iter()
            .filter_map(|(file, _)| {
                let h = header(&file).ok().flatten()?;
                let name = file.file_name()?.to_string_lossy().into_owned();
                if h.kind != "session_meta" || h.source != "vscode" || !is_uuid(&h.id) || !name.ends_with(&format!("-{}.jsonl", h.id)) {
                    return None;
                }
                if !seen.insert(h.id.clone()) {
                    return None;
                }
                Some(CodexRollout { id: h.id, folder: h.cwd, url: file })
            })
            .collect()
    }

    /// The branch the thread started on. None until the log's first line is complete.
    pub fn branch(url: &Path) -> Option<Option<String>> {
        header(url).ok().flatten().map(|h| h.branch)
    }
}

fn header(url: &Path) -> io::Result<Option<Header>> {
    let file = File::open(url)?;
    let mut reader = BufReader::new(file.take(256 * 1024));
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Ok(None);
    }
    let Ok(Value::Object(v)) = serde_json::from_slice::<Value>(&line) else {
        return Err(io::Error::other("bad header"));
    };
    let Some(payload) = v.get("payload").and_then(Value::as_object) else { return Err(io::Error::other("bad header")) };
    let s = |key: &str| payload.get(key).and_then(Value::as_str).map(str::to_string);
    let (Some(kind), Some(id), Some(source)) = (v.get("type").and_then(Value::as_str), s("id"), s("source")) else {
        return Err(io::Error::other("bad header"));
    };
    Ok(Some(Header {
        kind: kind.to_string(),
        id,
        source,
        cwd: s("cwd"),
        branch: payload.get("git").and_then(|g| g.get("branch")).and_then(Value::as_str).map(str::to_string),
    }))
}
