<h1><img src="docs/Watcher-Icon.png" width="48" height="48" align="absmiddle" alt=""> Watcher</h1>

Track Claude, Codex, Cursor and Google Antigravity from the Mac menu bar. Click a row to open the corresponding app or jump to the thread when a direct link is available. Mark a result **Done** when you've reviewed it.

<p align="center">
  <img src="docs/Watcher-Blue.png" width="540" alt="Watcher in the Mac menu bar showing weekly usage left for Codex and Claude, one question, one session ready for review, and two running agents">
</p>

## Install

You'll need macOS 15 or later and at least one supported desktop app. Watcher supports Apple silicon and Intel Macs.

**From source** — Install Swift 6 or later using Xcode or Apple's Command Line Tools. If you don't have either, run `xcode-select --install` in Terminal and finish the installation. Download and unpack the source or clone the project. Open Terminal in the project folder and run

```bash
./install.sh
```

Watcher builds locally, installs in Applications, and opens in the menu bar. There's no Dock icon. A developer account isn't required. If the system Applications folder isn't writable, the installer uses your personal Applications folder. To pick a folder yourself, run `./install.sh "$HOME/Applications"`.

**From a notarized release** — If a release includes a notarized `Watcher.zip`, unzip it, move Watcher to Applications and open it. This route needs no developer tools. A locally built archive uses an ad hoc signature and is for local testing.

## Using Watcher

| Indicator | What it means |
| --- | --- |
| Red dot | An agent needs input, permission or a plan review, or reported an error. |
| Checkmark with a count | Completed or interrupted sessions are ready for review. |
| Spinner | Sessions are running. Unknown states stay out of this count. |
| Info circle | Watcher is using recent Codex logs because the current session database is unavailable. |
| Amber triangle | Open the panel to see which data is missing or uncertain. |

A row shows its git branch when the agent works on one other than `main` or `master`. Hover over the row to read a long name in full. Claude's branch follows the session, Codex's is normally the one the thread started on, and Cursor's is the latest one it saved. Codex cloud chats and Antigravity don't show a branch.

Watcher refreshes every ten seconds and when you open the panel. When Claude ends a turn with a question, it stays in **Needs you** while the matching summary is available, even after the session closes. You can mark it **Done**. Answer active requests in the corresponding app.

Watcher plays a chime when an agent finishes successfully, including when Claude ends with a question. Several completions in one refresh play one sound. Startup, interruptions and permission requests stay silent. Use **Settings → Preview Completion Sound** to try it or turn it off with **Play Sound on Completion**.

**Done** hides that result across restarts. A new turn brings the session back. You have five seconds to undo, or use **Settings → Show Done Sessions Again**. Each section shows the newest sessions first. Watcher counts all available reviews and shows the latest 12 first. Use **Show earlier reviews** to expand the list.

<img src="docs/Running.png" width="344" alt="Watcher showing Codex and Claude usage left, two running agents and no outstanding reviews">

## Coverage and privacy

- **Claude Desktop** — Watcher reads the Code tab's live sessions and local details. When Claude closes a finished session, Watcher can still show the review while Claude retains its detail file. Terminal sessions and Cowork are excluded.
- **Codex** — Watcher reads unarchived desktop threads, local event logs and the desktop cloud catalog. Helper threads, known imports from Claude and ordinary ChatGPT chats are excluded. Cloud status is inferred from local timestamps and can lag. Codex permission requests and questions are not reliably distinguishable from running work.
- **Cursor** — Watcher reads the desktop agent catalog in `~/Library/Application Support/Cursor/User/globalStorage/state.vscdb`. It skips drafts, archived sessions, helpers and ordinary chat. Pending decisions and plans appear in **Needs you**. A cloud agent with a saved background agent ID opens directly. Local rows open Cursor.
- **Google Antigravity** — Watcher reads the desktop app’s `~/.gemini/antigravity/conversation_summaries.db`. It skips child sessions. A saved waiting status appears in **Needs you**. A row opens the app. This reader requires the SQLite summary catalog and does not cover the separate IDE or CLI.
- **Recent activity** — Cursor and Antigravity show the last seven days of activity. Their saved statuses can lag behind the apps. After 30 minutes without an update, a running session switches to **Status unknown**.
- **Local files** — In addition to the catalogs above, Watcher reads `~/.claude/sessions`, `~/.claude/projects`, `~/Library/Application Support/Claude/claude-code-sessions` and `~/.codex`. From the Claude transcripts in `~/.claude/projects` it keeps only the branch name. It doesn't open your project folders. It opens SQLite databases read-only. It doesn't install hooks or send session data to a server. Selecting a row asks the corresponding app to open it.
- **Storage** — Watcher saves session identifiers and timestamps for Done marks and Claude reviews in `~/Library/Application Support/Watcher`. It doesn't save titles, prompts, commands or summaries there. The panel can display titles, project names, branch names and summaries, so check it before screen sharing.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| No sessions | Start a desktop session and reopen Watcher. The app expects the standard storage locations above. |
| Amber triangle | Read the panel message. Reopen the affected desktop app and let it finish writing its files. If the warning persists, report the app versions and the warning text. Keep logs and databases private. |
| Status unknown | A local Codex turn with no log activity for 30 minutes is excluded from the running count. Check it in Codex. |
| Installation stops at an existing app | Watcher refuses to replace a different app or a symbolic link. Choose a different destination. |
| Swift build fails | Run `swift --version` and check for Swift 6 or later. Update Xcode or the Command Line Tools if needed. |

Watcher retries on each refresh. If the newest Codex database is unreadable, Watcher checks older compatible databases and looks for desktop session logs modified in the last seven days under `~/.codex/sessions`. Older sessions may be missing and some titles may show the folder name. Cloud chats still depend on the cloud catalog. If Watcher loses access to activity data, affected chats show **Status unknown**.

Cursor can recover missing fields from its saved session headers. Watcher skips sessions when it cannot verify whether they are archived or belong to a helper. Changes to required tables or log formats can still require a Watcher update.

## Update or remove

For a Git checkout, run `git pull` and `./install.sh` again. For a downloaded source folder, run the installer in the new folder.

To remove Watcher, choose **Settings → Quit Watcher** and move the app to the Trash. Optionally remove `~/Library/Application Support/Watcher` and `~/Library/Caches/watcher-build` to clear saved review state and build files.

## Development

| Command | Result |
| --- | --- |
| `./scripts/test.sh` | Run the Swift tests with synthetic sessions. |
| `./scripts/test-installer.sh` | Test safe replacement in a temporary folder. |
| `./scripts/build-app.sh` | Build `build/Watcher.app` for this Mac without installing it. |
| `WATCHER_UNIVERSAL=1 ./scripts/build-app.sh` | Build both architectures using Xcode. |
| `build/Watcher.app/Contents/MacOS/Watcher --sample` | Preview the panel with fictional sessions. |

For a public release, set `WATCHER_SIGN_IDENTITY` to a Developer ID Application identity and `WATCHER_NOTARY_PROFILE` to a configured `notarytool` keychain profile. Run `./scripts/release.sh`. The script sends the signed app to Apple for notarization, staples and verifies the ticket, and creates `build/Watcher.zip` with a SHA-256 checksum printed in Terminal. Publishing is a separate step.

## Linux and Windows

`desktop/` holds a Linux and Windows build of the same app: same panel, same groups, same Done, Undo, Settings and chime. It's native Rust with no web view. A Rust core (`desktop/core`) reads the same local files as the Mac app, and the panel (`desktop/native`) is drawn with [Slint](https://slint.dev) on the GPU, reproducing the SwiftUI design. Watcher follows the agents' folders for changes, so the panel updates about a tenth of a second after a session does.

**Run from source.** You'll need Rust (stable) and, on Linux, the ALSA, fontconfig and xkbcommon development packages (Debian/Ubuntu: `libasound2-dev libfontconfig-dev libxkbcommon-dev`; Fedora: `alsa-lib-devel fontconfig-devel libxkbcommon-devel`).

```bash
cd desktop
cargo run -p watcher              # real sessions
cargo run -p watcher -- --sample  # fictional sessions
```

**Install.** Download from the repository's **Releases** page:

| System | File | How |
| --- | --- | --- |
| Debian, Ubuntu, Mint, Pop!_OS | `watcher_<version>_amd64.deb` | `sudo apt install ./watcher_<version>_amd64.deb` |
| Fedora, RHEL, Rocky, Alma | `watcher-<version>-1.x86_64.rpm` | `sudo dnf install ./watcher-<version>-1.x86_64.rpm` |
| Any other Linux (Arch, openSUSE, ...) | `watcher-<version>-linux-x86_64.tar.gz` | Unpack it, then run `./install.sh` (no sudo; `./install.sh --remove` takes it out) |
| Windows 10 and 11 | `Watcher-Setup-<version>-x64.exe` | Run it. It installs for you only (no admin) and can start Watcher when you sign in. The `.zip` holds just `watcher.exe`. |

The Linux builds need a distro from 2022 or newer (glibc 2.35), x86_64. Every package adds a menu entry and starts Watcher at login. The Windows installer isn't code-signed yet, so SmartScreen may ask you to confirm (**More info** → **Run anyway**).

**Packages.** The **Desktop** GitHub workflow tests and builds every file above on each push to `desktop/`; pushing a tag like `v0.5.2` publishes them as a release. Linux is built on Ubuntu 22.04 so it runs on older distros too. To build by hand in `desktop/native/packaging/`: `linux/build-deb.sh`, `linux/build-rpm.sh`, `linux/build-tar.sh` (output in `desktop/target/`), and on Windows `iscc windows/watcher.iss` with [Inno Setup](https://jrsoftware.org/isinfo.php).

**Where it reads.** Same apps, platform folders: Claude in `~/.config/Claude` (Windows: `%APPDATA%\Claude`), Cursor in `~/.config/Cursor` (`%APPDATA%\Cursor`), plus `~/.claude`, `~/.codex` and `~/.gemini/antigravity`. Watcher saves its own state in `~/.local/share/Watcher` (Windows: `%APPDATA%\Watcher`).

**Beyond the desktop apps.** The Linux and Windows build also finds agents the Mac app doesn't:

- Claude Code started anywhere: a terminal, VS Code, JetBrains or another app like OpenMausBot. Watcher names the app that started it and the model it uses.
- Codex in the terminal (`codex` and `codex exec`), from the last 7 days.
- Other agent CLIs it recognizes by their running program: Gemini CLI, Aider, OpenCode, Goose, Crush, Amp, Copilot CLI, Qwen Code, Cursor CLI and more. They don't share their status, so they show as open, not running or done.
- Models loaded in Ollama or LM Studio, in a **Loaded models** group. It isn't counted in the tray.

These sessions have no page to open, so clicking them does nothing.

**Tracking.** Settings → Tracking… lists the AI services found on this computer under **On this device**, each with a switch and the account signed in there (from Claude Code's and Codex's saved settings, and Cursor's and Antigravity's own settings database, read-only). A service that's off isn't read at all, its sessions are hidden and its usage dial goes away. Services Watcher knows but can't find here sit in a folded **Not on this device** section, with no switch. Saved in `settings.json`.

**Usage from your accounts.** The usage dials can come straight from your Claude and ChatGPT accounts instead of the apps' logs, so they're right even when you haven't used the app in a while. Watcher asks Anthropic (`api.anthropic.com/api/oauth/usage`) and OpenAI (`chatgpt.com/backend-api/wham/usage`) for your limits, using the sign-in Claude Code and Codex already saved on this computer. These calls only read your limits: they don't run a model or use tokens. Watcher asks every two minutes, and again when you open the panel if the figure is over 30 seconds old.

- It reads the sign-in fresh for each request and never logs or copies it. Only accounts you link are kept, by the provider's own tool, in Watcher's folder.
- It never refreshes or rewrites a sign-in, so it can't sign you out of Claude Code or Codex. When a sign-in has expired, Watcher sends nothing and uses the logs until you open that app again.
- HTTPS only, no redirects, only those two hosts, 8-second timeout, and it backs off for five minutes after an error.
- It only asks for a service whose switch is on: turn Claude or OpenAI Codex off and Watcher stops asking. Tracking shows where each figure comes from. Cursor isn't read this way; Antigravity is, once linked (below).

**The dials.** Each dial shows the 5-hour window: how much is left and when it ends ("5-hour until 2:40 PM"), or "not started" when no 5-hour window is open. The weekly figure sits under it as a number ("Weekly 76% left · Sat").

**Linking accounts.** **Link an AI service** offers the web sign-ins first: Claude, ChatGPT · Codex and Google Antigravity, then local models and Cursor.

- **Claude** and **ChatGPT · Codex** sign in on the provider's own page in your browser, through the provider's own tool (`claude auth login`, `codex login`) run quietly in the background, no terminal. The new sign-in is kept in Watcher's own folder (`accounts/<id>`, readable only by you), separate from the apps' own, so you can follow a second account. It shows under **Linked** with its own switch and usage dial. Without Codex installed, the first link fetches OpenAI's tool with `npx`, which needs Node.js. **Remove** deletes Watcher's copy of that sign-in.
- **Google Antigravity** signs in with Google on the web through Google's Antigravity CLI (`agy login`), then reads the 5-hour and weekly limits with `agy usage --json` every five minutes. It gets two dials, one per model group: **AG · Gemini** and **AG · Claude + GPT**, each with its own 5-hour dial and weekly figure, side by side. agy keeps the sign-in in the system keyring, shared with the Antigravity app, so there is one Antigravity account per computer. When agy isn't installed, Watcher downloads Google's build (about 130 MB; about 330 MB on Windows) into its own folder, checked against the checksum in Google's release manifest. It doesn't run Google's install script, which also edits shell profiles. Removing the account only stops Watcher reading it; it doesn't sign Antigravity out. Works on Linux, macOS and Windows (on Windows, Google ships the tool as a single program, also checked against its checksum).
- **Cursor** has no web sign-in that shares usage, so it opens the app, or its download page when it isn't installed.
- **Local models** links Ollama or LM Studio on another computer by its address. Only addresses on your own network are accepted (private, link-local and loopback ranges), and Watcher checks something answers before keeping it.
- An expired sign-in shows **Sign in** on its row. While a sign-in waits, **Open page** reopens the provider's page (only pages on claude.com, claude.ai, anthropic.com, openai.com, chatgpt.com or accounts.google.com are opened) and **Cancel** stops it. Watcher never sees your password. API keys aren't offered: they belong to pay-as-you-go API accounts and can't show a Pro or Plus plan's 5-hour and weekly limits.

**Privacy.** Apart from the usage check above, it's all local. Watcher reads process names and arguments, never their memory or their screen. It only talks to Ollama and LM Studio on this computer (127.0.0.1) and on servers you link on your own network, with short timeouts. On Windows it only sees program names, so it can't tell which model another agent CLI uses.

**Differences from the Mac app.**

- The tray icon is square, because Linux and Windows trays don't allow a variable-width pill. It shows the most urgent state and its count, plus the amber triangle. Hover for the full summary.
- The tray spinner is a still arc. It doesn't animate.
- On Wayland, Watcher runs through XWayland so it can place its panel next to the tray.
- GNOME needs the AppIndicator extension to show tray icons. KDE, Cinnamon, XFCE and most other desktops work as is.
- The chime is a synthesized glass tone, since the macOS Glass sound can't ship.
- The panel closes when you click anywhere else, like the Mac popover.

| Command (in `desktop/`) | Result |
| --- | --- |
| `cargo test --workspace` | Run the core and app tests. |
| `cargo run -p watcher-core --example dump` | Print what the core reads on this machine. |

## Claude usage

Claude keeps no usage figure on the Mac, so Watcher's Claude ring only shows a limit hit until you add the small Claude mod in `claude-mod/`. It saves your 5-hour and weekly usage to a file Watcher reads, each time the figures move, and calls no server. Install it once for every Claude session:

```bash
claude plugin marketplace add "$PWD/claude-mod"
claude plugin install watcher-usage@watcher
```

## License

Watcher uses the [MIT license](LICENSE). Geist and Space Mono ship under their respective [Geist](Support/Fonts/Geist-OFL.txt) and [Space Mono](Support/Fonts/SpaceMono-OFL.txt) font licenses.
