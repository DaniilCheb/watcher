//! Sessions and the list the panel shows. A port of `Session.swift` and `ListModel.swift`.

use serde::{Deserialize, Serialize};

/// Seconds since 1970, like Swift's `Date`.
pub type Time = f64;

pub fn now() -> Time {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum AgentApp {
    Claude,
    Codex,
    Cursor,
    Antigravity,
    /// An agent Watcher found by its running program, such as Gemini CLI or Aider.
    Other,
}

impl AgentApp {
    pub fn name(self) -> &'static str {
        match self {
            AgentApp::Claude => "Claude",
            AgentApp::Codex => "Codex",
            AgentApp::Cursor => "Cursor",
            AgentApp::Antigravity => "Antigravity",
            AgentApp::Other => "Agent",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            AgentApp::Claude => "claude",
            AgentApp::Codex => "codex",
            AgentApp::Cursor => "cursor",
            AgentApp::Antigravity => "antigravity",
            AgentApp::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
pub struct SessionKey {
    pub app: AgentApp,
    pub id: String,
}

impl SessionKey {
    pub fn new(app: AgentApp, id: impl Into<String>) -> Self {
        Self { app, id: id.into() }
    }

    /// "claude:abc", used by the panel to address a row.
    pub fn token(&self) -> String {
        format!("{}:{}", self.app.tag(), self.id)
    }

    pub fn parse(token: &str) -> Option<Self> {
        let (app, id) = token.split_once(':')?;
        let app = match app {
            "claude" => AgentApp::Claude,
            "codex" => AgentApp::Codex,
            "cursor" => AgentApp::Cursor,
            "antigravity" => AgentApp::Antigravity,
            "other" => AgentApp::Other,
            _ => return None,
        };
        Some(Self::new(app, id))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Reason {
    Question,
    Permission { tool: Option<String> },
    Error,
    /// The turn is over, but it ended with a question. Unlike `Question`, nothing is blocked mid-turn.
    Reply,
    Decision,
    Plan,
    /// The turn was cut short by a usage limit. `resets` is None once the limit has reset, or if it's unknown.
    Limit { resets: Option<Time> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SessionState {
    Running,
    NeedsYou { reason: Reason },
    #[serde(rename_all = "camelCase")]
    Ready { stopped_early: bool },
    Unknown,
}

impl SessionState {
    pub fn needs(reason: Reason) -> Self {
        SessionState::NeedsYou { reason }
    }
    pub fn ready() -> Self {
        SessionState::Ready { stopped_early: false }
    }
    pub fn stopped() -> Self {
        SessionState::Ready { stopped_early: true }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: SessionKey,
    pub title: String,
    pub project: String,
    /// The git branch the agent works in. None on the main branch, outside git, or when the app doesn't save it.
    pub branch: Option<String>,
    pub state: SessionState,
    /// The agent's own summary. Only shown on finished rows.
    pub summary: Option<String>,
    pub since: Time,
    /// Opens the session in its own app.
    pub link: Option<String>,
    /// The model the agent uses, as the app names it ("claude-opus-5-5").
    pub model: Option<String>,
    /// The app that started the agent when it isn't the agent's own app ("OpenMausBot", "Terminal").
    pub via: Option<String>,
    /// The agent's name when `app` is `Other` ("Gemini CLI").
    pub tool: Option<String>,
}

impl Row {
    pub fn new(id: SessionKey, title: impl Into<String>, project: impl Into<String>, state: SessionState, since: Time) -> Self {
        Row {
            id,
            title: title.into(),
            project: project.into(),
            branch: None,
            state,
            summary: None,
            since,
            link: None,
            model: None,
            via: None,
            tool: None,
        }
    }

    /// The agent's name: the app, or the tool Watcher found.
    pub fn agent(&self) -> String {
        self.tool.clone().unwrap_or_else(|| self.id.app.name().to_string())
    }

    /// "arcade · Claude Opus 5.5 · OpenMausBot". Parts that aren't known are left out.
    pub fn source(&self) -> String {
        let agent = match self.model.as_deref().map(model_name) {
            Some(m) if m.starts_with(self.agent().as_str()) => m,
            Some(m) => format!("{} {}", self.agent(), m),
            None => self.agent(),
        };
        [Some(self.project.clone()).filter(|p| !p.is_empty()), Some(agent), self.via.clone()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// The second line. Times are left to the panel, which knows the user's locale.
    pub fn detail(&self) -> Option<String> {
        use Reason::*;
        match &self.state {
            SessionState::Running => None,
            SessionState::NeedsYou { reason } => Some(match reason {
                Question | Reply => "Waiting for your answer".into(),
                Permission { tool: Some(tool) } => format!("Waiting for permission to use {tool}"),
                Permission { tool: None } => "Waiting for permission".into(),
                Decision => "Waiting for your input".into(),
                Plan => "Plan ready for review".into(),
                Error => "Stopped with an error".into(),
                Limit { resets: Some(_) } => "Usage limit until".into(),
                Limit { resets: None } => "Stopped at the usage limit".into(),
            }),
            SessionState::Ready { stopped_early: true } => Some("Stopped early".into()),
            SessionState::Ready { stopped_early: false } => self.summary.clone(),
            SessionState::Unknown if self.id.app == AgentApp::Other => Some("Open · this agent doesn’t share its status".into()),
            SessionState::Unknown => Some("Status unknown".into()),
        }
    }

    pub fn can_be_done(&self) -> bool {
        matches!(
            &self.state,
            SessionState::Ready { .. }
                | SessionState::NeedsYou { reason: Reason::Error | Reason::Reply | Reason::Limit { .. } }
        )
    }

    fn is_needs_you(&self) -> bool {
        matches!(self.state, SessionState::NeedsYou { .. })
    }
    fn is_ready(&self) -> bool {
        matches!(self.state, SessionState::Ready { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ListModel {
    /// Newest first.
    pub needs_you: Vec<Row>,
    /// Newest first.
    pub ready: Vec<Row>,
    /// Most recently started first, then rows whose status is unknown.
    pub running: Vec<Row>,
}

impl ListModel {
    pub fn new(rows: &[Row]) -> Self {
        let mut newest: Vec<Row> = rows.to_vec();
        // Stable, like Swift's sort for equal times in practice.
        newest.sort_by(|a, b| b.since.partial_cmp(&a.since).unwrap_or(std::cmp::Ordering::Equal));
        let needs_you = newest.iter().filter(|r| r.is_needs_you()).cloned().collect();
        let ready = newest.iter().filter(|r| r.is_ready()).cloned().collect();
        let running = newest
            .iter()
            .filter(|r| r.state == SessionState::Running)
            .chain(newest.iter().filter(|r| r.state == SessionState::Unknown))
            .cloned()
            .collect();
        ListModel { needs_you, ready, running }
    }

    pub fn is_empty(&self) -> bool {
        self.needs_you.is_empty() && self.ready.is_empty() && self.running.is_empty()
    }

    /// Leaves out rows whose status is unknown.
    pub fn running_count(&self) -> usize {
        self.running.iter().filter(|r| r.state == SessionState::Running).count()
    }

    pub fn spoken_summary(&self) -> String {
        let parts: Vec<String> = [
            (self.needs_you.len(), "needs you"),
            (self.ready.len(), "ready for review"),
            (self.running_count(), "running"),
        ]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, label)| format!("{n} {label}"))
        .collect();
        if parts.is_empty() { "Nothing needs you".into() } else { parts.join(", ") }
    }
}

/// A readable model name: "claude-opus-5-5" is "Claude Opus 5.5", "claude-sonnet-4-5-20250929" is
/// "Claude Sonnet 4.5". Other names stay as the app wrote them.
pub fn model_name(id: &str) -> String {
    // "gpt-5.6-sol" → "GPT-5.6 Sol"
    if let Some(rest) = id.strip_prefix("gpt-") {
        let mut parts = rest.split('-');
        let version = parts.next().unwrap_or("");
        let words: Vec<String> = parts
            .map(|p| {
                let mut c = p.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            })
            .collect();
        return [format!("GPT-{version}")].into_iter().chain(words).collect::<Vec<_>>().join(" ");
    }
    let Some(rest) = id.strip_prefix("claude-") else { return id.to_string() };
    let mut words: Vec<String> = Vec::new();
    let mut version: Vec<&str> = Vec::new();
    for part in rest.split('-') {
        if part.chars().all(|c| c.is_ascii_digit()) {
            // A date stamp ends the name.
            if part.len() >= 6 {
                break;
            }
            version.push(part);
        } else if version.is_empty() {
            let mut chars = part.chars();
            if let Some(first) = chars.next() {
                words.push(first.to_uppercase().chain(chars).collect());
            }
        } else {
            break;
        }
    }
    if words.is_empty() {
        return id.to_string();
    }
    let mut name = format!("Claude {}", words.join(" "));
    if !version.is_empty() {
        name.push(' ');
        name.push_str(&version.join("."));
    }
    name
}

pub fn short_duration(interval: f64) -> String {
    let minutes = (interval.max(0.0) / 60.0) as i64;
    if minutes < 1 {
        "now".into()
    } else if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 24 * 60 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}d", minutes / (24 * 60))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SessionWarning {
    Claude,
    Codex,
    CodexFallback,
    CodexLog,
    Cloud,
    Cursor,
    Antigravity,
    Missing,
    Unknown,
    Saved,
}

impl SessionWarning {
    pub const ALL: [SessionWarning; 10] = [
        Self::Claude, Self::Codex, Self::CodexFallback, Self::CodexLog, Self::Cloud,
        Self::Cursor, Self::Antigravity, Self::Missing, Self::Unknown, Self::Saved,
    ];

    pub fn message(self) -> &'static str {
        match self {
            Self::Claude => "Some Claude sessions couldn’t be read.",
            Self::Codex => "The Codex session database couldn’t be read.",
            Self::CodexFallback => "Using Codex logs from the last 7 days. Some sessions may be missing.",
            Self::CodexLog => "Some Codex session logs couldn’t be read.",
            Self::Cloud => "Codex cloud status may be incomplete.",
            Self::Cursor => "Some Cursor sessions couldn’t be read.",
            Self::Antigravity => "Some Antigravity sessions couldn’t be read.",
            Self::Missing => "Start a session in Claude, Codex, Cursor or Antigravity.",
            Self::Unknown => "Some sessions have an unknown status.",
            Self::Saved => "Watcher couldn’t save your review list.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SessionSnapshot {
    pub rows: Vec<Row>,
    pub warnings: Vec<SessionWarning>,
    pub usage: crate::usage::Usage,
    /// Models loaded in local runners, after Tracking.
    pub local_models: Vec<crate::detect::LocalModel>,
    /// Every model seen this refresh, including ones Tracking hides: model id and where it was seen.
    pub models: std::collections::BTreeMap<String, String>,
}

#[cfg(test)]
mod model_name_tests {
    use super::model_name;

    #[test]
    fn readable_model_names() {
        assert_eq!(model_name("claude-opus-5-5"), "Claude Opus 5.5");
        assert_eq!(model_name("claude-haiku-4-5-20251001"), "Claude Haiku 4.5");
        assert_eq!(model_name("gpt-5.6-sol"), "GPT-5.6 Sol");
        assert_eq!(model_name("gpt-5.5"), "GPT-5.5");
        assert_eq!(model_name("llama3.2:3b"), "llama3.2:3b");
    }
}
