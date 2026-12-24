//! Finds AI agents by their running programs, the app that started each one, and models that
//! local runners have loaded. Read-only: it lists processes and asks runners on this computer only.

use crate::model::*;
use crate::util::last_component;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// Lower case, without a folder or `.exe`.
    pub name: String,
    /// The command line. Empty where the system doesn't share it.
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub started: Option<Time>,
}

/// One look at every process, taken once per refresh.
#[derive(Debug, Default)]
pub struct ProcessTable {
    procs: HashMap<u32, Proc>,
}

/// Agents Watcher recognizes by their program, and the names it shows.
pub const AGENTS: &[(&str, &str)] = &[
    ("gemini", "Gemini CLI"),
    ("aider", "Aider"),
    ("opencode", "OpenCode"),
    ("goose", "Goose"),
    ("crush", "Crush"),
    ("amp", "Amp"),
    ("copilot", "Copilot CLI"),
    ("qwen", "Qwen Code"),
    ("cursor-agent", "Cursor CLI"),
    ("droid", "Droid"),
    ("kiro-cli", "Kiro CLI"),
    ("auggie", "Auggie"),
    ("plandex", "Plandex"),
    ("codebuff", "Codebuff"),
];

/// Apps that start agents. The first one found going up from an agent names where it runs.
const LAUNCHERS: &[(&str, &str)] = &[
    ("openmausbot", "OpenMausBot"),
    ("code", "VS Code"),
    ("code-insiders", "VS Code"),
    ("codium", "VSCodium"),
    ("cursor", "Cursor"),
    ("windsurf", "Windsurf"),
    ("zed", "Zed"),
    ("zed-editor", "Zed"),
    ("idea", "IntelliJ IDEA"),
    ("pycharm", "PyCharm"),
    ("webstorm", "WebStorm"),
    ("goland", "GoLand"),
    ("rustrover", "RustRover"),
    ("clion", "CLion"),
    ("tmux", "tmux"),
    ("zellij", "Zellij"),
    ("screen", "screen"),
    ("konsole", "Konsole"),
    ("yakuake", "Yakuake"),
    ("gnome-terminal-server", "Terminal"),
    ("ptyxis", "Terminal"),
    ("ptyxis-agent", "Terminal"),
    ("kgx", "Terminal"),
    ("xfce4-terminal", "Terminal"),
    ("mate-terminal", "Terminal"),
    ("lxterminal", "Terminal"),
    ("tilix", "Tilix"),
    ("terminator", "Terminator"),
    ("kitty", "kitty"),
    ("alacritty", "Alacritty"),
    ("wezterm-gui", "WezTerm"),
    ("ghostty", "Ghostty"),
    ("foot", "foot"),
    ("xterm", "XTerm"),
    ("warp", "Warp"),
    ("windowsterminal", "Windows Terminal"),
    ("openconsole", "Windows Terminal"),
    ("conhost", "Console"),
];

/// Programs that run other programs. An agent's name is the script they run.
const RUNNERS: &[&str] = &["node", "bun", "deno", "python", "python3", "uv", "uvx", "npx", "pipx", "env"];

fn plain_name(path: &str) -> String {
    let base = path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase();
    for ext in [".exe", ".js", ".mjs", ".cjs", ".py", ".cmd"] {
        if let Some(stem) = base.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    base
}

fn is_runner(name: &str) -> bool {
    RUNNERS.contains(&name) || (name.starts_with("python") && name[6..].chars().all(|c| c.is_ascii_digit() || c == '.'))
}

impl ProcessTable {
    pub fn new(procs: Vec<Proc>) -> Self {
        ProcessTable { procs: procs.into_iter().map(|p| (p.pid, p)).collect() }
    }

    pub fn scan() -> Self {
        Self::new(system::processes())
    }

    pub fn get(&self, pid: u32) -> Option<&Proc> {
        self.procs.get(&pid)
    }

    /// The program a process runs: its own name, or the script a runner like node runs.
    pub fn program(p: &Proc) -> String {
        let first = p.args.first().map(|a| plain_name(a)).unwrap_or_else(|| p.name.clone());
        if !is_runner(&first) && !is_runner(&p.name) {
            return if p.args.is_empty() { p.name.clone() } else { first };
        }
        p.args.iter().skip(1).find(|a| !a.starts_with('-')).map(|a| plain_name(a)).unwrap_or(first)
    }

    /// The app that started `pid`, such as "OpenMausBot", "VS Code" or "Konsole".
    pub fn launcher(&self, pid: u32) -> Option<String> {
        let mut current = self.procs.get(&pid)?.ppid;
        for _ in 0..16 {
            if current <= 1 {
                return None;
            }
            let p = self.procs.get(&current)?;
            let names = [p.name.clone(), p.args.first().map(|a| plain_name(a)).unwrap_or_default()];
            if let Some((_, label)) = LAUNCHERS.iter().find(|(n, _)| names.iter().any(|m| m == n)) {
                return Some(label.to_string());
            }
            current = p.ppid;
        }
        None
    }

    fn agent_of(p: &Proc) -> Option<(&'static str, &'static str)> {
        let program = Self::program(p);
        AGENTS.iter().copied().find(|(key, _)| *key == program)
    }

    /// Recognized agents that are running, one row each. A helper an agent starts isn't counted again.
    pub fn agents(&self, now: Time) -> Vec<Row> {
        let mut rows = Vec::new();
        for p in self.procs.values() {
            let Some((key, label)) = Self::agent_of(p) else { continue };
            if self.procs.get(&p.ppid).and_then(Self::agent_of).map_or(false, |(k, _)| k == key) {
                continue;
            }
            let started = p.started.unwrap_or(now);
            let id = SessionKey::new(AgentApp::Other, format!("{key}-{}-{}", p.pid, started as i64));
            let folder = p.cwd.as_deref().map(last_component).filter(|f| !f.is_empty() && f != "/");
            let mut row = Row::new(id, folder.clone().unwrap_or_else(|| label.to_string()), "", SessionState::Unknown, started);
            row.tool = Some(label.to_string());
            row.model = model_arg(&p.args);
            row.via = self.launcher(p.pid);
            rows.push(row);
        }
        rows.sort_by(|a, b| b.since.partial_cmp(&a.since).unwrap_or(std::cmp::Ordering::Equal));
        rows
    }
}

/// `--model x`, `--model=x` or `-m x`.
fn model_arg(args: &[String]) -> Option<String> {
    let mut iter = args.iter();
    while let Some(a) = iter.next() {
        if let Some(v) = a.strip_prefix("--model=") {
            return Some(v.to_string()).filter(|v| !v.is_empty());
        }
        if a == "--model" || a == "-m" {
            return iter.next().filter(|v| !v.starts_with('-')).cloned();
        }
    }
    None
}

// MARK: Local models

/// A model a local runner holds in memory.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel {
    pub runner: String,
    pub name: String,
    pub detail: Option<String>,
}

fn gigabytes(bytes: f64) -> String {
    format!("{:.1} GB", bytes / 1e9)
}

/// Asks Ollama and LM Studio on this computer, and on any server linked in Tracking, which
/// models they have loaded. Silent when none runs.
pub fn local_models(servers: &[String]) -> Vec<LocalModel> {
    let ollama = std::env::var("OLLAMA_HOST").ok().and_then(|h| host_port(&h, 11434)).unwrap_or(("127.0.0.1".into(), 11434));
    let mut found = Vec::new();
    ollama_models(&ollama, "Ollama", &mut found);
    lm_studio_models(&("127.0.0.1".into(), 1234), "LM Studio", &mut found);
    for s in servers {
        // A linked server answers as whichever runner it is.
        let Some(at) = host_port(s, 11434) else { continue };
        ollama_models(&at, &format!("Ollama on {}", at.0), &mut found);
        lm_studio_models(&at, &format!("LM Studio on {}", at.0), &mut found);
    }
    found
}

/// Whether a linked server answers as Ollama or LM Studio, and which.
pub fn server_kind(address: &str) -> Option<&'static str> {
    let at = host_port(address, 11434)?;
    if http_get(&at.0, at.1, "/api/ps").is_some() {
        Some("Ollama")
    } else if http_get(&at.0, at.1, "/api/v0/models").is_some() {
        Some("LM Studio")
    } else {
        None
    }
}

/// A server address as typed, cleaned up to "host:port", or None when it isn't one.
pub fn clean_address(text: &str) -> Option<String> {
    let (host, port) = host_port(text, 11434)?;
    let ok = !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':'));
    ok.then(|| format!("{host}:{port}"))
}

fn ollama_models(at: &(String, u16), runner: &str, found: &mut Vec<LocalModel>) {
    if let Some(body) = http_get(&at.0, at.1, "/api/ps") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
            for m in v.get("models").and_then(|m| m.as_array()).into_iter().flatten() {
                let Some(name) = m.get("name").or_else(|| m.get("model")).and_then(|n| n.as_str()) else { continue };
                let vram = m.get("size_vram").and_then(|s| s.as_f64()).unwrap_or(0.0);
                let size = m.get("size").and_then(|s| s.as_f64()).unwrap_or(0.0);
                let detail = if vram > 0.0 {
                    Some(format!("{} on the GPU", gigabytes(vram)))
                } else if size > 0.0 {
                    Some(format!("{} in memory", gigabytes(size)))
                } else {
                    None
                };
                found.push(LocalModel { runner: runner.into(), name: name.into(), detail });
            }
        }
    }
}

fn lm_studio_models(at: &(String, u16), runner: &str, found: &mut Vec<LocalModel>) {
    if let Some(body) = http_get(&at.0, at.1, "/api/v0/models") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
            for m in v.get("data").and_then(|m| m.as_array()).into_iter().flatten() {
                if m.get("state").and_then(|s| s.as_str()) != Some("loaded") {
                    continue;
                }
                let Some(name) = m.get("id").and_then(|n| n.as_str()) else { continue };
                let detail = m.get("type").and_then(|t| t.as_str()).map(|t| match t {
                    "llm" => "Language model".to_string(),
                    "vlm" => "Vision model".to_string(),
                    "embeddings" => "Embeddings".to_string(),
                    other => other.to_string(),
                });
                found.push(LocalModel { runner: runner.into(), name: name.into(), detail });
            }
        }
    }
}

/// "0.0.0.0:11434", "http://localhost:11434" or "localhost" as a host to call and a port.
fn host_port(text: &str, default_port: u16) -> Option<(String, u16)> {
    let rest = text.trim().trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (rest, default_port),
    };
    let host = match host {
        "" | "0.0.0.0" | "[::]" | "::" => "127.0.0.1",
        h => h,
    };
    Some((host.to_string(), port))
}

/// Addresses a runner may live at: this computer, or a private network such as home Wi-Fi
/// or Tailscale. Nothing on the public internet is called.
fn is_private(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            v.is_loopback() || v.is_private() || v.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        std::net::IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// A plain GET to a runner. Only this computer and private networks are called.
fn http_get(host: &str, port: u16, path: &str) -> Option<String> {
    let addr: SocketAddr = (host, port).to_socket_addrs().ok()?.find(|a| is_private(a.ip()))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(150)).ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(800))).ok()?;
    stream.set_write_timeout(Some(Duration::from_millis(300))).ok()?;
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {host}:{port}\r\nAccept: application/json\r\nConnection: close\r\n\r\n").ok()?;
    let mut data = Vec::new();
    stream.take(4 * 1024 * 1024).read_to_end(&mut data).ok()?;
    let text = String::from_utf8_lossy(&data);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.") || !head.split_whitespace().nth(1).map_or(false, |c| c == "200") {
        return None;
    }
    Some(body.to_string())
}

// MARK: Processes on each system

#[cfg(target_os = "linux")]
mod system {
    use super::Proc;
    use std::fs;

    fn boot_time() -> Option<f64> {
        fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find_map(|l| l.strip_prefix("btime ").and_then(|v| v.trim().parse().ok()))
    }

    pub fn processes() -> Vec<Proc> {
        let boot = boot_time();
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
        let Ok(entries) = fs::read_dir("/proc") else { return vec![] };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            let dir = entry.path();
            let Ok(stat) = fs::read_to_string(dir.join("stat")) else { continue };
            // The name sits in brackets and may hold spaces, so read the fields after the last one.
            let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else { continue };
            let comm = stat[open + 1..close].to_lowercase();
            let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
            let ppid = fields.get(1).and_then(|f| f.parse().ok()).unwrap_or(0);
            let started = fields.get(19).and_then(|f| f.parse::<f64>().ok()).zip(boot).map(|(t, b)| b + t / ticks);
            let args: Vec<String> = fs::read(dir.join("cmdline"))
                .map(|d| d.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
                .unwrap_or_default();
            let name = fs::read_link(dir.join("exe"))
                .ok()
                .and_then(|p| p.file_name().map(|n| super::plain_name(&n.to_string_lossy())))
                .unwrap_or(comm);
            let cwd = fs::read_link(dir.join("cwd")).ok().map(|p| p.to_string_lossy().into_owned());
            out.push(Proc { pid, ppid, name, args, cwd, started });
        }
        out
    }
}

#[cfg(windows)]
mod system {
    use super::Proc;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };

    /// Windows shares names and parents freely. Command lines and folders need more access, so they're left out.
    pub fn processes() -> Vec<Proc> {
        let mut out = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut entry) != 0;
            while ok {
                let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
                let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
                out.push(Proc {
                    pid: entry.th32ProcessID,
                    ppid: entry.th32ParentProcessID,
                    name: super::plain_name(&exe),
                    ..Default::default()
                });
                ok = Process32NextW(snap, &mut entry) != 0;
            }
            CloseHandle(snap);
        }
        out
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    pub fn processes() -> Vec<super::Proc> {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, ppid: u32, name: &str, args: &[&str]) -> Proc {
        Proc { pid, ppid, name: name.into(), args: args.iter().map(|a| a.to_string()).collect(), cwd: Some("/home/me/arcade".into()), started: Some(100.0) }
    }

    #[test]
    fn finds_agents_run_by_node_or_python_once() {
        let table = ProcessTable::new(vec![
            proc(10, 1, "konsole", &["/usr/bin/konsole"]),
            proc(11, 10, "bash", &["/bin/bash"]),
            proc(12, 11, "node", &["node", "/usr/lib/node_modules/@google/gemini-cli/dist/gemini.js", "-m", "gemini-2.5-pro"]),
            proc(13, 12, "node", &["node", "/usr/lib/node_modules/@google/gemini-cli/dist/gemini.js"]),
            proc(14, 11, "python3", &["/usr/bin/python3", "/home/me/.local/bin/aider", "--model=sonnet"]),
            proc(15, 11, "vim", &["vim", "gemini.md"]),
        ]);
        let rows = table.agents(200.0);
        assert_eq!(rows.len(), 2);
        let gemini = rows.iter().find(|r| r.tool.as_deref() == Some("Gemini CLI")).unwrap();
        assert_eq!(gemini.model.as_deref(), Some("gemini-2.5-pro"));
        assert_eq!(gemini.via.as_deref(), Some("Konsole"));
        assert_eq!(gemini.title, "arcade");
        assert_eq!(gemini.source(), "Gemini CLI gemini-2.5-pro · Konsole");
        let aider = rows.iter().find(|r| r.tool.as_deref() == Some("Aider")).unwrap();
        assert_eq!(aider.model.as_deref(), Some("sonnet"));
    }

    #[test]
    fn names_the_launching_app() {
        let table = ProcessTable::new(vec![
            proc(2, 1, "openmausbot", &["/tmp/.mount_x/openmausbot"]),
            proc(3, 2, "openmausbot", &["/tmp/.mount_x/openmausbot", "--type=utility"]),
            proc(4, 3, "claude", &["claude", "--output-format", "stream-json"]),
            proc(5, 1, "claude", &["claude"]),
        ]);
        assert_eq!(table.launcher(4).as_deref(), Some("OpenMausBot"));
        assert_eq!(table.launcher(5), None);
    }

    #[test]
    fn reads_runner_addresses() {
        assert_eq!(host_port("0.0.0.0:11500", 11434), Some(("127.0.0.1".into(), 11500)));
        assert_eq!(host_port("http://localhost", 11434), Some(("localhost".into(), 11434)));
    }

    #[test]
    fn scans_this_computer() {
        // Watcher's own test run is a process, so a working scan finds something.
        #[cfg(any(target_os = "linux", windows))]
        assert!(!ProcessTable::scan().procs.is_empty());
    }
}
