//! Signing in from Tracking runs the service's own sign-in, never one of Watcher's.
//!
//! Claude Code (`claude auth login`) and the Codex CLI (`codex login`) open the provider's page
//! in the browser and take the answer back on a local address, so nothing needs typing. For
//! this computer's own sign-in they save it where they always do. For an account linked in
//! Tracking they save it in a folder of Watcher's (CLAUDE_CONFIG_DIR, CODEX_HOME), so the
//! account used every day is left alone. Watcher then reads the saved sign-in like any other:
//! it never sees a password and never acts as their app.
//!
//! When a tool isn't installed, npx fetches the provider's own published package to run it.
//! Antigravity signs in with Google's Antigravity CLI (`agy login`), which keeps the sign-in in
//! the system keyring it shares with the Antigravity app (see watcher_core::antigravity).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use watcher_core::util::find_program;
use watcher_core::App;

/// How long a sign-in may take before Watcher stops waiting for it.
pub const SIGN_IN_TIME: Duration = Duration::from_secs(600);

/// The program and its arguments, or None when neither the tool nor npx is here.
pub fn command(app: App, home: &Path) -> Option<(PathBuf, Vec<&'static str>)> {
    let (name, args, package): (&str, &[&str], &str) = match app {
        App::Claude => ("claude", &["auth", "login", "--claudeai"], "@anthropic-ai/claude-code"),
        App::Codex => ("codex", &["login"], "@openai/codex"),
        App::Antigravity => return watcher_core::antigravity::tool(home).map(|t| (t, vec!["login"])),
        _ => return None,
    };
    if let Some(tool) = find_program(name, home) {
        return Some((tool, args.to_vec()));
    }
    let npx = find_program("npx", home)?;
    let mut all = vec!["-y", package];
    all.extend_from_slice(args);
    Some((npx, all))
}

/// Whether the service's own tool is installed, so nothing needs fetching first.
pub fn has_tool(app: App, home: &Path) -> bool {
    match app {
        App::Claude => find_program("claude", home).is_some(),
        App::Codex => find_program("codex", home).is_some(),
        App::Antigravity => watcher_core::antigravity::tool(home).is_some(),
        _ => false,
    }
}

pub struct SignIn {
    child: Child,
    pub started: Instant,
    log: PathBuf,
}

/// Starts a sign-in. `folder` is where a linked account's sign-in goes; None is this
/// computer's own. Err says why it couldn't, in words for the panel.
pub fn start(app: App, home: &Path, folder: Option<&Path>, log: &Path) -> Result<SignIn, String> {
    let Some((tool, args)) = command(app, home) else {
        return Err(match app {
            App::Codex => "Needs Node.js or the Codex CLI to sign in from here.".into(),
            App::Antigravity => "Needs Google's Antigravity CLI to sign in from here.".into(),
            _ => "Needs Node.js or Claude Code to sign in from here.".into(),
        });
    };
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let out = private_file(log).map_err(|_| "Couldn't start the sign-in.".to_string())?;
    let err = out.try_clone().map_err(|_| "Couldn't start the sign-in.".to_string())?;
    let mut cmd = Command::new(&tool);
    cmd.args(&args).stdin(Stdio::null()).stdout(out).stderr(err);
    // npx and the tools are Node scripts: give them the folder their own Node lives in.
    if let Some(dir) = tool.parent() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let joined = std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&path)));
        if let Ok(p) = joined {
            cmd.env("PATH", p);
        }
    }
    if let Some(dir) = folder {
        std::fs::create_dir_all(dir).map_err(|_| "Couldn't make a folder for the account.".to_string())?;
        private_dir(dir);
        match app {
            App::Claude => cmd.env("CLAUDE_CONFIG_DIR", dir),
            App::Codex => cmd.env("CODEX_HOME", dir),
            _ => &mut cmd,
        };
    } else {
        cmd.env_remove("CLAUDE_CONFIG_DIR").env_remove("CODEX_HOME");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let child = cmd.spawn().map_err(|_| "Couldn't start the sign-in.".to_string())?;
    Ok(SignIn { child, started: Instant::now(), log: log.to_path_buf() })
}

impl SignIn {
    /// None while it runs; then whether it signed in. Gives up after SIGN_IN_TIME.
    pub fn poll(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                let _ = std::fs::remove_file(&self.log);
                Some(status.success())
            }
            Ok(None) if self.started.elapsed() > SIGN_IN_TIME => {
                self.cancel();
                Some(false)
            }
            Ok(None) => None,
            Err(_) => Some(false),
        }
    }

    pub fn cancel(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.log);
    }

    /// The sign-in page the tool printed, for when the browser didn't open by itself. Only a
    /// page on the provider's own site is offered.
    pub fn page(&self) -> Option<String> {
        let text = std::fs::read_to_string(&self.log).ok()?;
        text.split_whitespace().find(|w| is_provider_page(w)).map(str::to_string)
    }
}

impl Drop for SignIn {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.cancel();
        }
    }
}

fn is_provider_page(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    ["claude.com", "claude.ai", "anthropic.com", "openai.com", "chatgpt.com", "accounts.google.com"]
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

#[cfg(unix)]
fn private_file(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)
}

#[cfg(not(unix))]
fn private_file(path: &Path) -> std::io::Result<File> {
    File::create(path)
}

/// A linked account's sign-in is only for this user to read.
fn private_dir(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_only_the_providers_own_pages() {
        assert!(is_provider_page("https://claude.com/cai/oauth/authorize?code=true"));
        assert!(is_provider_page("https://auth.openai.com/oauth/authorize?x=1"));
        assert!(is_provider_page("https://accounts.google.com/o/oauth2/auth?x=1"));
        assert!(!is_provider_page("https://google.com.evil.example/x"));
        assert!(!is_provider_page("https://claude.com.evil.example/x"));
        assert!(!is_provider_page("http://claude.com/x"));
        assert!(!is_provider_page("https://evilclaude.com/x"));
    }
}
