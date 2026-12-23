//! Where each app keeps its files on Linux and Windows.
//!
//! | | Linux | Windows |
//! | --- | --- | --- |
//! | Claude Desktop details | `~/.config/Claude/claude-code-sessions` | `%APPDATA%\Claude\claude-code-sessions` |
//! | Cursor catalog | `~/.config/Cursor/User/globalStorage/state.vscdb` | `%APPDATA%\Cursor\User\globalStorage\state.vscdb` |
//! | Claude live sessions, Codex, Antigravity | `~/.claude`, `~/.codex`, `~/.gemini` | `%USERPROFILE%\.claude`, `.codex`, `.gemini` |
//! | Watcher's own files | `~/.local/share/Watcher` | `%APPDATA%\Watcher` |

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Paths {
    pub home: PathBuf,
    /// `~/.config` on Linux, `%APPDATA%` on Windows.
    pub config: PathBuf,
    /// The first folder that exists wins. Windows Store installs keep a redirected copy.
    pub claude_details: Vec<PathBuf>,
    pub cursor_catalog: PathBuf,
    /// Where the Watcher mod for Claude saves its figures. The first file that exists wins.
    pub claude_usage: Vec<PathBuf>,
}

impl Paths {
    /// The layout for this computer.
    pub fn system() -> Paths {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let config = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
        let mut paths = Paths::with(&home, &config, &Self::data_dir());
        #[cfg(windows)]
        if let Some(local) = dirs::data_local_dir() {
            // Claude from the Microsoft Store writes through a package folder.
            if let Ok(entries) = std::fs::read_dir(local.join("Packages")) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if name.starts_with("claude") || name.starts_with("anthropic") {
                        paths.claude_details.push(entry.path().join("LocalCache").join("Roaming").join("Claude").join("claude-code-sessions"));
                    }
                }
            }
        }
        // Keep reading the macOS location, which an unchanged copy of the mod still uses.
        paths.claude_usage.push(home.join("Library").join("Application Support").join("Watcher").join("claude-usage.json"));
        paths
    }

    /// `config` is `~/.config` on Linux and `%APPDATA%` on Windows.
    pub fn with(home: &Path, config: &Path, data: &Path) -> Paths {
        Paths {
            home: home.to_path_buf(),
            config: config.to_path_buf(),
            claude_details: vec![config.join("Claude").join("claude-code-sessions")],
            cursor_catalog: config.join("Cursor").join("User").join("globalStorage").join("state.vscdb"),
            claude_usage: vec![data.join("claude-usage.json")],
        }
    }

    /// Watcher's own folder.
    pub fn data_dir() -> PathBuf {
        dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("Watcher")
    }
}
