//! Which apps and models Watcher tracks. A source that's off isn't read at all.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    ClaudeDesktop,
    ClaudeElsewhere,
    CodexDesktop,
    CodexTerminal,
    CodexCloud,
    Cursor,
    Antigravity,
    OtherAgents,
    LocalModels,
}

impl Source {
    pub const ALL: [Source; 9] = [
        Source::ClaudeDesktop,
        Source::ClaudeElsewhere,
        Source::CodexDesktop,
        Source::CodexTerminal,
        Source::CodexCloud,
        Source::Cursor,
        Source::Antigravity,
        Source::OtherAgents,
        Source::LocalModels,
    ];

    /// Saved in settings.json. Never change one.
    pub fn id(self) -> &'static str {
        match self {
            Source::ClaudeDesktop => "claude-desktop",
            Source::ClaudeElsewhere => "claude-elsewhere",
            Source::CodexDesktop => "codex-desktop",
            Source::CodexTerminal => "codex-terminal",
            Source::CodexCloud => "codex-cloud",
            Source::Cursor => "cursor",
            Source::Antigravity => "antigravity",
            Source::OtherAgents => "other-agents",
            Source::LocalModels => "local-models",
        }
    }

    pub fn parse(id: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::ClaudeDesktop => "Claude app",
            Source::ClaudeElsewhere => "Claude Code everywhere else",
            Source::CodexDesktop => "Codex app",
            Source::CodexTerminal => "Codex in the terminal",
            Source::CodexCloud => "Codex cloud",
            Source::Cursor => "Cursor",
            Source::Antigravity => "Google Antigravity",
            Source::OtherAgents => "Other agents",
            Source::LocalModels => "Local models",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Source::ClaudeDesktop => "The Code tab in Claude Desktop",
            Source::ClaudeElsewhere => "Terminals, editors and apps that run Claude Code",
            Source::CodexDesktop => "Threads in the Codex desktop app",
            Source::CodexTerminal => "codex and codex exec sessions",
            Source::CodexCloud => "Cloud tasks listed in the Codex app",
            Source::Cursor => "Agents in the Cursor app",
            Source::Antigravity => "Agents in the Antigravity app",
            Source::OtherAgents => "Gemini CLI, Aider, OpenCode, Goose and more, by their running program",
            Source::LocalModels => "Models loaded in Ollama or LM Studio",
        }
    }
}

/// An app as a whole. Turning one off stops its sessions and hides its usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum App {
    Claude,
    Codex,
    Cursor,
    Antigravity,
    OtherAgents,
    LocalModels,
}

impl App {
    pub const ALL: [App; 6] = [App::Claude, App::Codex, App::Cursor, App::Antigravity, App::OtherAgents, App::LocalModels];

    /// Saved in settings.json. Never change one.
    pub fn id(self) -> &'static str {
        match self {
            App::Claude => "claude",
            App::Codex => "codex",
            App::Cursor => "cursor",
            App::Antigravity => "antigravity",
            App::OtherAgents => "other-agents",
            App::LocalModels => "local-models",
        }
    }

    pub fn parse(id: &str) -> Option<App> {
        App::ALL.into_iter().find(|a| a.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            App::Claude => "Claude",
            App::Codex => "OpenAI Codex",
            App::Cursor => "Cursor",
            App::Antigravity => "Google Antigravity",
            App::OtherAgents => "Other agents",
            App::LocalModels => "Local models",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            App::Claude => "Claude app and Claude Code, with usage left",
            App::Codex => "GPT in the Codex app, terminal and cloud, with usage left",
            App::Cursor => "Agents in the Cursor app",
            App::Antigravity => "Agents in the Antigravity app",
            App::OtherAgents => "Gemini CLI, Aider, OpenCode, Goose and more",
            App::LocalModels => "Models loaded in Ollama or LM Studio",
        }
    }

    /// The places this app's sessions come from. One means the app has no finer switches.
    pub fn sources(self) -> &'static [Source] {
        match self {
            App::Claude => &[Source::ClaudeDesktop, Source::ClaudeElsewhere],
            App::Codex => &[Source::CodexDesktop, Source::CodexTerminal, Source::CodexCloud],
            App::Cursor => &[Source::Cursor],
            App::Antigravity => &[Source::Antigravity],
            App::OtherAgents => &[Source::OtherAgents],
            App::LocalModels => &[Source::LocalModels],
        }
    }

    pub fn of(source: Source) -> App {
        App::ALL.into_iter().find(|a| a.sources().contains(&source)).unwrap_or(App::OtherAgents)
    }
}

/// Saved with the other settings. Everything is on until turned off.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tracking {
    #[serde(default)]
    pub off_apps: BTreeSet<String>,
    #[serde(default)]
    pub off_sources: BTreeSet<String>,
    #[serde(default)]
    pub off_models: BTreeSet<String>,
    /// Don't ask Anthropic and OpenAI for usage with the sign-in their apps saved.
    #[serde(default)]
    pub no_account_usage: bool,
    /// Ollama or LM Studio on another computer, linked in Tracking, as "host:port".
    #[serde(default)]
    pub servers: Vec<String>,
}

impl Tracking {
    /// The panel offers one switch per app. Finer choices saved by an earlier version have no
    /// switch to undo them anymore, so they're dropped instead of hiding things for good.
    /// Returns whether anything changed.
    pub fn only_apps(&mut self) -> bool {
        let finer = !self.off_sources.is_empty() || !self.off_models.is_empty() || self.no_account_usage;
        self.off_sources.clear();
        self.off_models.clear();
        self.no_account_usage = false;
        finer
    }

    /// A source counts only while its app is on too. Its own switch is kept, so turning the app
    /// back on brings back exactly what was on before.
    pub fn tracks(&self, source: Source) -> bool {
        self.tracks_app(App::of(source)) && !self.off_sources.contains(source.id())
    }

    pub fn tracks_app(&self, app: App) -> bool {
        !self.off_apps.contains(app.id())
    }

    /// Whether this app's own switch for the source is on, whatever the app's.
    pub fn source_switch(&self, source: Source) -> bool {
        !self.off_sources.contains(source.id())
    }

    pub fn set_app(&mut self, app: App, on: bool) {
        if on {
            self.off_apps.remove(app.id());
        } else {
            self.off_apps.insert(app.id().to_string());
        }
    }

    pub fn account_usage(&self) -> bool {
        !self.no_account_usage
    }

    pub fn tracks_model(&self, model: Option<&str>) -> bool {
        model.map_or(true, |m| !self.off_models.contains(m))
    }

    pub fn set_source(&mut self, source: Source, on: bool) {
        if on {
            self.off_sources.remove(source.id());
        } else {
            self.off_sources.insert(source.id().to_string());
        }
    }

    pub fn set_model(&mut self, model: &str, on: bool) {
        if on {
            self.off_models.remove(model);
        } else {
            self.off_models.insert(model.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_on_until_turned_off() {
        let mut t = Tracking::default();
        assert!(Source::ALL.iter().all(|s| t.tracks(*s)));
        t.set_source(Source::LocalModels, false);
        t.set_model("llama3.2", false);
        assert!(!t.tracks(Source::LocalModels));
        assert!(!t.tracks_model(Some("llama3.2")));
        assert!(t.tracks_model(None));
        let saved: Tracking = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(saved, t);
        t.set_source(Source::LocalModels, true);
        assert!(t.tracks(Source::LocalModels));
    }

    #[test]
    fn an_app_switch_covers_its_sources_and_keeps_them() {
        let mut t = Tracking::default();
        t.set_source(Source::CodexCloud, false);
        t.set_app(App::Codex, false);
        assert!(!t.tracks(Source::CodexDesktop) && !t.tracks(Source::CodexTerminal));
        assert!(t.tracks(Source::ClaudeDesktop));
        t.set_app(App::Codex, true);
        assert!(t.tracks(Source::CodexDesktop) && !t.tracks(Source::CodexCloud));
        // Settings saved before app switches existed still load.
        let old: Tracking = serde_json::from_str(r#"{"offSources":["cursor"]}"#).unwrap();
        assert!(!old.tracks(Source::Cursor) && old.account_usage());
        // Only app switches are offered now, so the finer ones are dropped.
        let mut t = old;
        t.set_model("gpt-5.5", false);
        assert!(t.only_apps());
        assert!(t.tracks(Source::Cursor) && t.tracks_model(Some("gpt-5.5")));
        assert!(!t.only_apps());
    }

    #[test]
    fn every_source_has_one_app() {
        for s in Source::ALL {
            assert_eq!(App::ALL.iter().filter(|a| a.sources().contains(&s)).count(), 1);
        }
        for a in App::ALL {
            assert_eq!(App::parse(a.id()), Some(a));
        }
    }

    #[test]
    fn ids_round_trip() {
        for s in Source::ALL {
            assert_eq!(Source::parse(s.id()), Some(s));
        }
    }
}
