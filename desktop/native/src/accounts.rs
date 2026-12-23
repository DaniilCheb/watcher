//! The Tracking page: the services on this computer with their accounts, the ones that
//! aren't here, and accounts linked from the web.
//!
//! A linked Claude or ChatGPT account signs in with the provider's own tool into a folder of
//! Watcher's (see signin.rs), then gets its own usage dial. A linked model server is an Ollama
//! or LM Studio on another computer of the person's, on their own network.

use crate::worker::{Account, Live};
use crate::{format, reconcile, signin, AccountData, AccountState, App, GaugeData, SwitchData};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use watcher_core::installed;
use watcher_core::{App as Agent, Paths, Usage};

/// An account or server linked in Tracking. Saved in settings.json.
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Linked {
    pub id: String,
    /// "claude", "codex", "antigravity" or "server".
    pub service: String,
    /// A server's "host:port".
    #[serde(default)]
    pub address: String,
    /// A server's runner, "Ollama" or "LM Studio".
    #[serde(default)]
    pub runner: String,
    /// Its switch in Tracking. Off: not asked, and no dial.
    #[serde(default = "yes")]
    pub on: bool,
}

fn yes() -> bool {
    true
}

impl Linked {
    fn app(&self) -> Option<Agent> {
        match self.service.as_str() {
            "claude" => Some(Agent::Claude),
            "codex" => Some(Agent::Codex),
            "antigravity" => Some(Agent::Antigravity),
            _ => None,
        }
    }

    /// Where its sign-in is kept. None for a server, or an id that isn't one of Watcher's.
    pub fn folder(&self) -> Option<PathBuf> {
        let safe = !self.id.is_empty() && self.id.len() < 64 && self.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let own = matches!(self.app(), Some(Agent::Claude | Agent::Codex));
        (safe && own).then(|| Paths::data_dir().join("accounts").join(&self.id))
    }

    fn account(&self) -> Option<Account> {
        if !self.on {
            return None;
        }
        let app = self.app()?;
        if app == Agent::Antigravity {
            // Its sign-in is the computer's own, kept by Google's CLI.
            return Some(Account { key: self.id.clone(), app, folder: None });
        }
        Some(Account { key: self.id.clone(), app, folder: Some(self.folder()?) })
    }

    fn email(&self, home: &std::path::Path) -> Option<String> {
        if self.app()? == Agent::Antigravity {
            // agy and the Antigravity app share one sign-in; the app's settings name it.
            return installed::email(Agent::Antigravity, &Paths::system());
        }
        let dir = self.folder()?;
        match self.app()? {
            Agent::Claude => watcher_core::account::claude_email(&watcher_core::account::claude_settings(home, Some(&dir))),
            _ => watcher_core::account::codex_email(&dir.join("auth.json")),
        }
    }
}

/// What Tracking knows about accounts, beyond what's saved.
#[derive(Default)]
pub struct Accounts {
    pub states: HashMap<String, AccountState>,
    /// Sign-ins under way, by account key: "claude" or "codex" for this computer's, or a
    /// linked account's id.
    signing: HashMap<String, signin::SignIn>,
    /// Linked accounts still signing in for the first time.
    pending: Vec<Linked>,
    errors: HashMap<String, String>,
    /// Linked accounts waiting for Watcher to fetch the provider's sign-in tool.
    fetching: Vec<String>,
    usage: HashMap<String, Live>,
    installed: Vec<Agent>,
    emails: HashMap<String, String>,
    poll: slint::Timer,
}

fn service_name(service: &str) -> &'static str {
    match service {
        "claude" => "Claude",
        "codex" => "ChatGPT · Codex",
        "antigravity" => "Google Antigravity",
        _ => "Model server",
    }
}

fn state_words(state: AccountState) -> (&'static str, bool) {
    match state {
        AccountState::Unknown => ("checking…", false),
        AccountState::Live => ("live usage", false),
        AccountState::Expired => ("sign-in expired", true),
        AccountState::SignedOut => ("not signed in", false),
        AccountState::Unavailable => ("account didn't answer", false),
    }
}

fn joined(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" · ")
}

/// "samarth" from "samarth@example.com", for a dial's title.
fn short_name(email: &str) -> &str {
    email.split('@').next().unwrap_or(email)
}

fn new_id(service: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{service}-{:x}", nanos & 0xffff_ffff_ffff)
}

impl App {
    /// Looks again at what's installed and who is signed in. Files only, nothing over the network.
    pub fn refresh_found(&mut self) {
        let paths = Paths::system();
        self.accounts.installed = Agent::ALL.into_iter().filter(|a| self.sample || installed::installed(*a, &paths)).collect();
        let mut emails = HashMap::new();
        for app in Agent::ALL {
            if let Some(e) = installed::email(app, &paths) {
                emails.insert(app.id().to_string(), e);
            }
        }
        for l in self.settings.linked.iter().chain(&self.accounts.pending) {
            if let Some(e) = l.email(&self.home) {
                emails.insert(l.id.clone(), e);
            }
        }
        self.accounts.emails = emails;
    }

    /// Clears what a sign-in left behind when Watcher quit before it finished: its log, and the
    /// empty folder of an account that never got linked. Only inside Watcher's own folders.
    pub fn tidy_sign_ins(&self) {
        let data = Paths::data_dir();
        if let Ok(logs) = std::fs::read_dir(data.join("sign-in")) {
            for f in logs.flatten() {
                let _ = std::fs::remove_file(f.path());
            }
        }
        let keep: Vec<PathBuf> = self.settings.linked.iter().filter_map(Linked::folder).collect();
        if let Ok(dirs) = std::fs::read_dir(data.join("accounts")) {
            for d in dirs.flatten() {
                let path = d.path();
                let ours = d.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink());
                // A folder holding a sign-in is never thrown away here, even if settings were lost.
                let signed_in = path.join(".credentials.json").exists() || path.join("auth.json").exists();
                if ours && !signed_in && !keep.contains(&path) {
                    let _ = std::fs::remove_dir_all(&path);
                }
            }
        }
    }

    /// Tells the account reader which linked accounts to ask.
    pub fn send_linked(&self) {
        if let Some(w) = &self.worker {
            w.linked(self.settings.linked.iter().filter_map(Linked::account).collect());
        }
    }

    pub fn render_tracking(&self) {
        let tracking = &self.settings.tracking;
        let a = &self.accounts;
        let mut here = Vec::new();
        let mut missing = Vec::new();
        for app in Agent::ALL {
            let email = a.emails.get(app.id()).map(String::as_str).unwrap_or("");
            let on = tracking.tracks_app(app);
            let mut status = String::new();
            let mut action = "";
            let mut warn = false;
            if matches!(app, Agent::Claude | Agent::Codex) && on {
                if a.signing.contains_key(app.id()) {
                    status = "finish signing in in your browser…".into();
                    action = "Cancel";
                } else if let Some(e) = a.errors.get(app.id()) {
                    status = e.clone();
                    warn = true;
                } else {
                    let state = a.states.get(app.id()).copied().unwrap_or_default();
                    let (words, w) = state_words(state);
                    status = words.into();
                    warn = w;
                    if matches!(state, AccountState::Expired | AccountState::SignedOut) && signin::command(app, &self.home).is_some() {
                        action = "Sign in";
                    }
                }
            }
            let row = SwitchData {
                kind: "app".into(),
                id: app.id().into(),
                label: app.label().into(),
                detail: app.detail().into(),
                on,
                sub: false,
                shown: true,
                account: joined(&[email, &status]).into(),
                action: action.into(),
                alt: self.page_button(app.id()).into(),
                warn,
            };
            if a.installed.contains(&app) {
                here.push(row);
            } else {
                missing.push(SwitchData { account: "Not found on this computer".into(), action: "".into(), alt: "".into(), ..row });
            }
        }
        let p = &self.panel;
        // Kept by id, so a switch that's flipped slides instead of being rebuilt.
        reconcile(&self.sources, here, |s| s.id.clone());
        reconcile(&self.missing, missing, |s| s.id.clone());
        reconcile(&self.linked, self.linked_rows(), |r| r.id.clone());
        p.set_missing_count(self.missing.row_count() as i32);
        if p.get_link_options().row_count() == 0 {
            p.set_link_options(ModelRc::new(VecModel::from(self.link_options())));
        }
        // Heights animate from the frame that first sees them, so draw one now.
        p.window().request_redraw();
    }

    /// Linked accounts and servers, as switches under the ones on this computer.
    fn linked_rows(&self) -> Vec<SwitchData> {
        let a = &self.accounts;
        let row = |l: &Linked, on: bool, account: String, action: &str, warn: bool| SwitchData {
            kind: "linked".into(),
            id: l.id.clone().into(),
            label: if l.service == "server" {
                format!("{} on {}", if l.runner.is_empty() { "Models" } else { &l.runner }, host_of(&l.address)).into()
            } else {
                service_name(&l.service).into()
            },
            detail: if l.service == "server" { "Linked server".into() } else { "Linked account".into() },
            on,
            sub: false,
            shown: true,
            account: account.into(),
            action: action.into(),
            alt: self.page_button(&l.id).into(),
            warn,
        };
        let mut rows = Vec::new();
        for l in &self.settings.linked {
            let email = a.emails.get(&l.id).map(String::as_str).unwrap_or("");
            if l.service == "server" {
                let n = self.local.iter().filter(|m| m.runner.ends_with(&format!(" on {}", host_of(&l.address)))).count();
                let loaded = match (l.on, n) {
                    (false, _) => String::new(),
                    (_, 0) => "no models loaded".to_string(),
                    (_, 1) => "1 model loaded".to_string(),
                    (_, n) => format!("{n} models loaded"),
                };
                rows.push(row(l, l.on, joined(&[&l.address, &loaded]), "Remove", false));
                continue;
            }
            let (status, action, warn) = if a.signing.contains_key(&l.id) {
                ("finish signing in in your browser…".to_string(), "Cancel", false)
            } else if let Some(e) = a.errors.get(&l.id) {
                (e.clone(), "Sign in", true)
            } else if !l.on {
                (String::new(), "Remove", false)
            } else {
                let state = a.states.get(&l.id).copied().unwrap_or_default();
                let same = l.service != "antigravity" && l.app().and_then(|app| a.emails.get(app.id())).is_some_and(|d| d == email);
                let (words, w) = if same && state == AccountState::Live { ("same account as on this computer", false) } else { state_words(state) };
                let action = if matches!(state, AccountState::Expired | AccountState::SignedOut) { "Sign in" } else { "Remove" };
                (words.to_string(), action, w)
            };
            rows.push(row(l, l.on, joined(&[email, &status]), action, warn));
        }
        for l in &a.pending {
            let (status, action) = if a.fetching.contains(&l.id) {
                (format!("Getting Google's Antigravity CLI ({})…", watcher_core::antigravity::DOWNLOAD_SIZE), "")
            } else if a.signing.contains_key(&l.id) {
                ("Finish signing in in your browser…".to_string(), "Cancel")
            } else {
                (a.errors.get(&l.id).cloned().unwrap_or_default(), "Remove")
            };
            rows.push(SwitchData { kind: "pending".into(), warn: a.errors.contains_key(&l.id), ..row(l, true, status, action, false) });
        }
        rows
    }

    /// The services "Link an AI service" offers, with what picking each one does.
    /// "Open page" once the sign-in has printed its page, in case the browser didn't open.
    fn page_button(&self, key: &str) -> &'static str {
        let ready = self.accounts.signing.get(key).is_some_and(|s| s.started.elapsed() > Duration::from_secs(4) && s.page().is_some());
        if ready { "Open page" } else { "" }
    }

    fn link_options(&self) -> Vec<AccountData> {
        let codex = if signin::has_tool(Agent::Codex, &self.home) {
            "Sign in on the web for 5-hour and weekly usage"
        } else {
            "Sign in on the web for 5-hour and weekly usage. Fetches OpenAI's sign-in tool the first time."
        };
        let fetch_words = format!(
            "Sign in with Google on the web for 5-hour and weekly usage. Fetches Google's Antigravity CLI ({}) the first time.",
            watcher_core::antigravity::DOWNLOAD_SIZE
        );
        let antigravity = if signin::has_tool(Agent::Antigravity, &self.home) {
            "Sign in with Google on the web for 5-hour and weekly usage"
        } else if watcher_core::antigravity::can_fetch() {
            fetch_words.as_str()
        } else {
            "Sign in with Google on the web. Needs Google's Antigravity CLI: opens its page."
        };
        let cursor = if self.accounts.installed.contains(&Agent::Cursor) {
            "No web sign-in that shares usage: Cursor keeps its limits to itself. Opens the app."
        } else {
            "No web sign-in that shares usage: Cursor keeps its limits to itself. Opens the download page."
        };
        let option = |id: &str, name: &str, status: &str| AccountData {
            id: id.into(),
            name: name.into(),
            status: status.into(),
            action: "".into(),
            warn: false,
        };
        // Web sign-ins first.
        vec![
            option("claude", "Claude", "Sign in on the web for 5-hour and weekly usage"),
            option("codex", "ChatGPT · Codex", codex),
            option("antigravity", "Google Antigravity", antigravity),
            option("server", "Local models", "Ollama or LM Studio on another computer on your network"),
            option("cursor", "Cursor", cursor),
        ]
    }

    /// A pick from "Link an AI service".
    pub fn link(&mut self, service: &str) {
        match service {
            "claude" | "codex" => {
                let l = Linked { id: new_id(service), service: service.into(), address: String::new(), runner: String::new(), on: true };
                self.accounts.pending.push(l.clone());
                self.start_sign_in(l.id.clone(), l.app(), l.folder());
                self.panel.set_picker_open(false);
            }
            "antigravity" => {
                self.panel.set_picker_open(false);
                self.link_antigravity();
            }
            "cursor" => {
                let url = if self.accounts.installed.contains(&Agent::Cursor) { "cursor://" } else { "https://cursor.com/downloads" };
                crate::platform::open_url(url);
                self.panel.set_picker_open(false);
            }
            _ => {}
        }
        self.render_tracking();
    }

    /// Antigravity has one sign-in per computer, so linking again signs that one in again.
    /// Without Google's CLI, Watcher fetches it first.
    fn link_antigravity(&mut self) {
        let busy = self.accounts.pending.iter().any(|l| l.service == "antigravity");
        if busy {
            return;
        }
        if let Some(l) = self.settings.linked.iter().find(|l| l.service == "antigravity").cloned() {
            if signin::has_tool(Agent::Antigravity, &self.home) {
                self.start_sign_in(l.id.clone(), l.app(), None);
                return self.render_tracking();
            }
        }
        let l = Linked { id: new_id("antigravity"), service: "antigravity".into(), address: String::new(), runner: String::new(), on: true };
        self.accounts.pending.push(l.clone());
        if signin::has_tool(Agent::Antigravity, &self.home) {
            self.start_sign_in(l.id.clone(), l.app(), None);
        } else if watcher_core::antigravity::can_fetch() {
            self.accounts.fetching.push(l.id.clone());
            let id = l.id.clone();
            std::thread::spawn(move || {
                let got = watcher_core::antigravity::fetch();
                crate::post(move |app| app.fetched_antigravity(&id, got.err()));
            });
        } else {
            self.accounts.pending.retain(|p| p.id != l.id);
            crate::platform::open_url("https://antigravity.google/docs/cli/");
        }
        self.render_tracking();
    }

    fn fetched_antigravity(&mut self, id: &str, error: Option<String>) {
        self.accounts.fetching.retain(|f| f != id);
        if !self.accounts.pending.iter().any(|l| l.id == id) {
            return;
        }
        match error {
            None => self.start_sign_in(id.to_string(), Some(Agent::Antigravity), None),
            Some(e) => {
                self.accounts.errors.insert(id.to_string(), e);
            }
        }
        self.link_options_changed();
        self.render_tracking();
    }

    /// The picker's words depend on what's installed, so they're made again.
    fn link_options_changed(&self) {
        self.panel.set_link_options(ModelRc::new(VecModel::from(self.link_options())));
    }

    /// The button on a row in Tracking: Sign in, Cancel or Remove.
    pub fn account_action(&mut self, row: SwitchData, what: &str) {
        let key = row.id.as_str();
        if what == "Remove" {
            return self.remove_linked(key);
        }
        if what == "Open page" {
            // Only a page on the provider's own site, as the sign-in tool printed it.
            if let Some(url) = self.accounts.signing.get(key).and_then(|s| s.page()) {
                crate::platform::open_url(&url);
            }
            return;
        }
        if let Some(mut s) = self.accounts.signing.remove(key) {
            s.cancel();
            self.finish_sign_in(key, false);
            return;
        }
        if let Some(app) = Agent::parse(key).filter(|a| matches!(a, Agent::Claude | Agent::Codex)) {
            self.start_sign_in(key.to_string(), Some(app), None);
        } else if let Some(l) = self.settings.linked.iter().find(|l| l.id == key).cloned() {
            self.start_sign_in(l.id.clone(), l.app(), l.folder());
        }
        self.render_tracking();
    }

    fn start_sign_in(&mut self, key: String, app: Option<Agent>, folder: Option<PathBuf>) {
        let Some(app) = app else { return };
        let log = Paths::data_dir().join("sign-in").join(format!("{key}.log"));
        match signin::start(app, &self.home, folder.as_deref(), &log) {
            Ok(s) => {
                self.accounts.errors.remove(&key);
                self.accounts.signing.insert(key, s);
                self.watch_sign_ins();
            }
            Err(e) => {
                self.accounts.errors.insert(key, e);
            }
        }
    }

    /// Checks running sign-ins once a second while any is under way.
    fn watch_sign_ins(&mut self) {
        if self.accounts.poll.running() {
            return;
        }
        self.accounts.poll.start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
            crate::with_app(|app| app.poll_sign_ins());
        });
    }

    fn poll_sign_ins(&mut self) {
        let done: Vec<(String, bool)> =
            self.accounts.signing.iter_mut().filter_map(|(k, s)| s.poll().map(|ok| (k.clone(), ok))).collect();
        if !self.accounts.signing.is_empty() && self.open {
            self.render_tracking();
        }
        for (key, ok) in done {
            self.accounts.signing.remove(&key);
            self.finish_sign_in(&key, ok);
        }
        if self.accounts.signing.is_empty() {
            self.accounts.poll.stop();
        }
    }

    fn finish_sign_in(&mut self, key: &str, ok: bool) {
        if let Some(i) = self.accounts.pending.iter().position(|l| l.id == key) {
            let l = self.accounts.pending.remove(i);
            let saved = match l.service.as_str() {
                // Saved in the keyring by Google's CLI; its exit says whether it worked.
                "antigravity" => true,
                _ => l.folder().is_some_and(|d| d.join(if l.service == "claude" { ".credentials.json" } else { "auth.json" }).is_file()),
            };
            if ok && saved {
                self.settings.linked.push(l);
                self.settings.save();
                self.send_linked();
            } else if let Some(dir) = l.folder() {
                // Only the empty folder Watcher made for this attempt.
                let _ = std::fs::remove_dir_all(dir);
            }
        } else if !ok {
            self.accounts.errors.insert(key.to_string(), "sign-in didn't finish".into());
        }
        if ok {
            self.accounts.errors.remove(key);
            if let Some(w) = &self.worker {
                w.ask_now(key);
            }
        }
        self.refresh_found();
        self.render_tracking();
    }

    /// "Remove" on a linked row: forgets it and deletes the sign-in Watcher kept for it.
    pub fn remove_linked(&mut self, id: &str) {
        if let Some(i) = self.accounts.pending.iter().position(|l| l.id == id) {
            let l = self.accounts.pending.remove(i);
            if let Some(dir) = l.folder() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
        if let Some(i) = self.settings.linked.iter().position(|l| l.id == id) {
            let l = self.settings.linked.remove(i);
            if let Some(dir) = l.folder() {
                let _ = std::fs::remove_dir_all(dir);
            }
            self.accounts.usage.remove(id);
            self.accounts.states.remove(id);
            self.accounts.errors.remove(id);
            self.settings.tracking.servers = self.servers();
            self.settings.save();
            self.send_linked();
            if let Some(w) = &self.worker {
                w.send(crate::worker::Cmd::Tracking(self.settings.tracking.clone()));
            }
        }
        self.render();
    }

    /// A linked row's switch.
    pub fn toggle_linked(&mut self, id: &str) {
        let Some(l) = self.settings.linked.iter_mut().find(|l| l.id == id) else { return };
        l.on = !l.on;
        self.settings.tracking.servers = self.servers();
        self.settings.save();
        self.send_linked();
        if let Some(w) = &self.worker {
            w.send(crate::worker::Cmd::Tracking(self.settings.tracking.clone()));
        }
        self.render();
    }

    fn servers(&self) -> Vec<String> {
        self.settings.linked.iter().filter(|l| l.service == "server" && l.on).map(|l| l.address.clone()).collect()
    }

    /// "Link" under Local models: checks that something answers before keeping it.
    pub fn add_server(&mut self, text: &str) {
        let Some(address) = watcher_core::detect::clean_address(text) else {
            self.panel.set_server_error("Type an address like 192.168.1.20:11434".into());
            return;
        };
        if self.settings.linked.iter().any(|l| l.address == address) {
            self.panel.set_server_error("That server is already linked.".into());
            return;
        }
        self.panel.set_server_error("".into());
        self.panel.set_server_busy(true);
        std::thread::spawn(move || {
            let kind = watcher_core::detect::server_kind(&address);
            crate::post(move |app| app.server_answered(address, kind));
        });
    }

    fn server_answered(&mut self, address: String, kind: Option<&'static str>) {
        self.panel.set_server_busy(false);
        let Some(runner) = kind else {
            self.panel.set_server_error(
                format!("Nothing answered at {address}. Only addresses on your own network can be linked.").into(),
            );
            return;
        };
        self.settings.linked.push(Linked { id: new_id("server"), service: "server".into(), address, runner: runner.into(), on: true });
        self.settings.tracking.servers = self.servers();
        self.settings.save();
        self.panel.set_picker_open(false);
        self.panel.set_server_entry(false);
        if let Some(w) = &self.worker {
            w.send(crate::worker::Cmd::Tracking(self.settings.tracking.clone()));
        }
        self.render_tracking();
    }

    /// From the account reader: how the last ask of this computer's own account went.
    pub fn set_account_state(&mut self, key: &str, state: AccountState) {
        if self.accounts.states.get(key) != Some(&state) {
            self.accounts.states.insert(key.to_string(), state);
            if state == AccountState::Live {
                self.accounts.errors.remove(key);
            }
            self.render_tracking();
        }
    }

    /// From the account reader: a linked account's state and usage.
    pub fn set_linked_usage(&mut self, key: &str, state: AccountState, live: Option<Live>) {
        self.accounts.states.insert(key.to_string(), state);
        match live {
            Some(l) => {
                self.accounts.usage.insert(key.to_string(), l);
            }
            None if state != AccountState::Unavailable => {
                self.accounts.usage.remove(key);
            }
            None => {}
        }
        self.render();
    }

    /// A dial for each linked account with figures, unless it's the account already shown.
    pub fn linked_gauges(&self, now: f64) -> Vec<GaugeData> {
        let mut out = Vec::new();
        for l in &self.settings.linked {
            let Some(live) = self.accounts.usage.get(&l.id).filter(|_| l.on) else { continue };
            let email = self.accounts.emails.get(&l.id);
            let device = l.app().and_then(|a| self.accounts.emails.get(a.id()));
            // Antigravity on this computer has no dial of its own, so its account always gets one.
            let shown = l.service != "antigravity" && self.settings.tracking.tracks_app(l.app().unwrap_or(Agent::Claude));
            if email.is_some() && email == device && shown {
                continue;
            }
            let name = email.map(|e| short_name(e)).unwrap_or(if l.service == "antigravity" { "" } else { "linked" });
            let (usage, base) = match live {
                Live::Claude(u) => (Usage { claude: Some(u.current(now)), codex: None }, "Claude"),
                Live::Codex(u) => (Usage { codex: Some(u.current(now)), claude: None }, "Codex"),
                // A dial per model group: Gemini, and Claude + GPT, each with its own limits.
                // "AG" keeps the title whole on a half-width dial.
                Live::Antigravity(groups) => {
                    for g in groups {
                        let usage = Usage { claude: Some(g.usage.current(now)), codex: None };
                        if let Some(d) = usage.view().claude.as_ref() {
                            out.push(format::gauge(&format!("{AG}{}", g.name), d, false));
                        }
                    }
                    continue;
                }
            };
            let view = usage.view();
            if let Some(g) = view.claude.as_ref().or(view.codex.as_ref()) {
                let title = if name.is_empty() { base.to_string() } else { format!("{base} · {name}") };
                out.push(format::gauge(&title, g, false));
            }
        }
        out
    }
}

/// Starts the title of each Antigravity dial.
pub const AG: &str = "AG · ";

fn host_of(address: &str) -> &str {
    address.rsplit_once(':').map_or(address, |(h, _)| h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tampered_id_has_no_folder() {
        let l = |id: &str| Linked { id: id.into(), service: "claude".into(), address: String::new(), runner: String::new(), on: true };
        assert!(l("claude-1a2b").folder().is_some());
        assert!(l("../../.ssh").folder().is_none());
        assert!(l("").folder().is_none());
        let server = Linked { service: "server".into(), ..l("server-1") };
        assert!(server.folder().is_none());
    }

    #[test]
    fn dial_names_use_the_email_name() {
        assert_eq!(short_name("sam@example.com"), "sam");
        assert_eq!(joined(&["a@b.c", "", "live usage"]), "a@b.c · live usage");
    }
}
