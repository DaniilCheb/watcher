//! Which AI services are on this computer, and which account each is signed in with.
//!
//! Everything here is a look at files and folders the apps already keep: nothing is run and
//! nothing goes over the network. An email is only shown in the panel, never sent anywhere.

use crate::account;
use crate::paths::Paths;
use crate::tracking::App;
use crate::util::find_program;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

/// Whether the service has left its files or its program on this computer.
pub fn installed(app: App, paths: &Paths) -> bool {
    let home = &paths.home;
    let config = &paths.config;
    let any = |list: &[PathBuf]| list.iter().any(|p| p.exists());
    let program = |names: &[&str]| names.iter().any(|n| find_program(n, home).is_some());
    match app {
        App::Claude => any(&[home.join(".claude"), home.join(".claude.json"), config.join("Claude")]) || program(&["claude"]),
        App::Codex => any(&[home.join(".codex"), config.join("Codex")]) || program(&["codex"]),
        App::Cursor => any(&[config.join("Cursor"), home.join(".cursor")]) || program(&["cursor"]),
        App::Antigravity => {
            any(&[config.join("Antigravity"), home.join(".gemini").join("antigravity").join("conversation_summaries.db")])
                || program(&["antigravity"])
        }
        App::OtherAgents => {
            any(&[
                home.join(".gemini").join("settings.json"),
                config.join("opencode"),
                home.join(".local").join("share").join("opencode"),
                home.join(".aider.conf.yml"),
                config.join("goose"),
            ]) || program(&["gemini", "aider", "opencode", "goose"])
        }
        App::LocalModels => {
            any(&[home.join(".ollama"), home.join(".lmstudio"), home.join(".cache").join("lm-studio")]) || program(&["ollama", "lms"])
        }
    }
}

/// The email the service is signed in with on this computer, when it keeps one where Watcher
/// can read it.
pub fn email(app: App, paths: &Paths) -> Option<String> {
    match app {
        App::Claude => account::claude_email(&account::claude_settings(&paths.home, None)),
        App::Codex => account::codex_email(&account::codex_credentials(&paths.home)),
        App::Cursor => editor_email(&paths.cursor_catalog, &["cursorAuth/cachedEmail"]),
        App::Antigravity => editor_email(&paths.config.join("Antigravity").join("User").join("globalStorage").join("state.vscdb"), &[]),
        App::OtherAgents | App::LocalModels => None,
    }
}

/// Cursor and Antigravity are VS Code underneath and keep their sign-in in its settings
/// database. A known key is read first; otherwise the first email in a sign-in entry.
fn editor_email(db: &Path, keys: &[&str]) -> Option<String> {
    if !db.is_file() {
        return None;
    }
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    conn.busy_timeout(std::time::Duration::from_millis(200)).ok()?;
    for key in keys {
        if let Ok(v) = conn.query_row("SELECT value FROM ItemTable WHERE key = ?1", [key], |r| r.get::<_, String>(0)) {
            if let Some(e) = find_email(&v) {
                return Some(e);
            }
        }
    }
    let mut q = conn
        .prepare("SELECT CAST(value AS TEXT) FROM ItemTable WHERE (key LIKE '%auth%' OR key LIKE '%account%') AND CAST(value AS TEXT) LIKE '%@%' LIMIT 20")
        .ok()?;
    let found = q.query_map([], |r| r.get::<_, String>(0)).ok()?.flatten().find_map(|v| find_email(&v));
    found
}

/// The first thing in `text` shaped like an email address.
pub fn find_email(text: &str) -> Option<String> {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-');
    for (i, _) in text.match_indices('@') {
        let start = text[..i].rfind(|c: char| !ok(c)).map_or(0, |s| s + 1);
        let end = text[i + 1..].find(|c: char| !ok(c)).map_or(text.len(), |e| i + 1 + e);
        let (user, domain) = (&text[start..i], text[i + 1..end].trim_end_matches('.'));
        if !user.is_empty() && domain.contains('.') && !domain.starts_with('.') {
            return Some(format!("{user}@{domain}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_an_email_in_settings_text() {
        assert_eq!(find_email(r#"{"user":{"email":"sam.n+ai@example.co.uk"}}"#).as_deref(), Some("sam.n+ai@example.co.uk"));
        assert_eq!(find_email("@nothing here"), None);
        assert_eq!(find_email("a@b"), None);
    }

    #[test]
    fn an_empty_home_has_nothing_installed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::with(dir.path(), &dir.path().join(".config"), &dir.path().join("data"));
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        assert!(installed(App::Codex, &paths));
        assert!(!installed(App::Cursor, &paths) || find_program("cursor", dir.path()).is_some());
        assert_eq!(email(App::Claude, &paths), None);
    }
}
