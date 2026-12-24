//! Antigravity's usage, through Google's own Antigravity CLI (`agy`).
//!
//! `agy login` signs in on Google's page in the browser, and `agy usage --json` reports the
//! 5-hour and weekly limits left for each group of models. Both are Google's documented
//! commands (antigravity.google/docs/cli/commands/usage). Watcher never touches the sign-in
//! itself: agy keeps it in the system keyring, shared with the Antigravity app.
//!
//! When agy isn't installed, Watcher fetches Google's published build into a folder of its own,
//! checked against the checksum in Google's release manifest. It doesn't run Google's install
//! script, which also edits shell profiles.

use crate::account::Fetch;
use crate::model::Time;
use crate::usage::{ClaudeUsage, UsageWindow};
use crate::util::{find_program, iso_date};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where Watcher keeps the agy it fetched.
pub fn own_tool() -> PathBuf {
    crate::Paths::data_dir().join("tools").join(if cfg!(windows) { "agy.exe" } else { "agy" })
}

/// agy on this computer, or the one Watcher fetched.
pub fn tool(home: &Path) -> Option<PathBuf> {
    find_program("agy", home).or_else(|| Some(own_tool()).filter(|p| p.is_file()))
}

const RELEASES: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/";
/// Google's builds are only taken from Google's own storage.
const DOWNLOADS: &str = "https://storage.googleapis.com/antigravity-public/";

fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux_amd64"),
        ("linux", "aarch64") => Some("linux_arm64"),
        ("macos", "x86_64") => Some("darwin_amd64"),
        ("macos", "aarch64") => Some("darwin_arm64"),
        ("windows", "x86_64") => Some("windows_amd64"),
        ("windows", "aarch64") => Some("windows_arm64"),
        _ => None,
    }
}

/// Whether Watcher can fetch agy here: Google builds it for Linux, macOS and Windows.
pub fn can_fetch() -> bool {
    platform().is_some()
}

/// How big Google's download is here.
pub const DOWNLOAD_SIZE: &str = if cfg!(windows) { "about 330 MB" } else { "about 130 MB" };

/// Fetches Google's agy into Watcher's folder. Blocks for the download (see DOWNLOAD_SIZE).
pub fn fetch() -> Result<PathBuf, String> {
    let platform = platform().ok_or("Install the Antigravity CLI from antigravity.google first.")?;
    let fail = |_: ureq::Error| "Couldn't download Google's Antigravity CLI.".to_string();
    let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(900))).build().new_agent();
    let text = agent
        .get(&format!("{RELEASES}{platform}.json"))
        .call()
        .map_err(fail)?
        .body_mut()
        .with_config()
        .limit(1 << 16)
        .read_to_string()
        .map_err(fail)?;
    let manifest: Value = serde_json::from_str(&text).map_err(|_| "Google's release list looked wrong.".to_string())?;
    let url = manifest.get("url").and_then(Value::as_str).unwrap_or("");
    let sha = manifest.get("sha512").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    // Linux and macOS get a tar.gz holding the program; Windows gets the program itself.
    let kind = if cfg!(windows) { ".exe" } else { ".tar.gz" };
    if !url.starts_with(DOWNLOADS) || !url.ends_with(kind) || sha.len() != 128 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Google's release list looked wrong, so nothing was installed.".into());
    }
    let dir = own_tool().parent().map(Path::to_path_buf).ok_or("No folder for the tool.")?;
    std::fs::create_dir_all(&dir).map_err(|_| "Couldn't make a folder for the tool.".to_string())?;
    let archive = dir.join(format!("agy-download{kind}"));
    let unpack = dir.join("agy-unpack");
    let tidy = || {
        let _ = std::fs::remove_file(&archive);
        let _ = std::fs::remove_dir_all(&unpack);
    };
    let result = (|| {
        let mut res = agent.get(url).call().map_err(fail)?;
        let mut reader = res.body_mut().with_config().limit(1 << 30).reader();
        let mut file = std::fs::File::create(&archive).map_err(|_| "Couldn't save the download.".to_string())?;
        let mut hash = <sha2::Sha512 as sha2::Digest>::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = reader.read(&mut buf).map_err(|_| "Couldn't download Google's Antigravity CLI.".to_string())?;
            if n == 0 {
                break;
            }
            sha2::Digest::update(&mut hash, &buf[..n]);
            std::io::Write::write_all(&mut file, &buf[..n]).map_err(|_| "Couldn't save the download.".to_string())?;
        }
        drop(file);
        let got: String = sha2::Digest::finalize(hash).iter().map(|b| format!("{b:02x}")).collect();
        if got != sha {
            return Err("The download didn't match Google's checksum, so nothing was installed.".to_string());
        }
        if cfg!(windows) {
            let _ = std::fs::remove_file(own_tool());
            std::fs::rename(&archive, own_tool()).map_err(|_| "Couldn't install the tool.".to_string())?;
            return Ok(own_tool());
        }
        let _ = std::fs::remove_dir_all(&unpack);
        std::fs::create_dir_all(&unpack).map_err(|_| "Couldn't unpack the tool.".to_string())?;
        let ok = Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&unpack)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let binary = unpack.join("antigravity");
        if !ok || !binary.is_file() {
            return Err("Couldn't unpack the tool.".to_string());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755));
        }
        let _ = std::fs::remove_file(own_tool());
        std::fs::rename(&binary, own_tool()).map_err(|_| "Couldn't install the tool.".to_string())?;
        Ok(own_tool())
    })();
    tidy();
    result
}

/// A command for agy that never asks for input and never updates itself mid-check.
pub fn command(tool: &Path) -> Command {
    let mut cmd = Command::new(tool);
    cmd.stdin(Stdio::null()).env("AGY_CLI_DISABLE_AUTO_UPDATE", "true").current_dir(std::env::temp_dir());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Asks agy for the usage of the account signed in to Antigravity on this computer.
pub fn usage(home: &Path, now: Time) -> Fetch<Vec<Group>> {
    let Some(tool) = tool(home) else { return Fetch::SignedOut };
    let mut cmd = command(&tool);
    cmd.args(["usage", "--json"]).stdout(Stdio::piped()).stderr(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else { return Fetch::Failed("couldn't run agy".into()) };
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut o = Vec::new();
        let mut e = Vec::new();
        if let Some(s) = out.as_mut() {
            let _ = s.take(1 << 20).read_to_end(&mut o);
        }
        if let Some(s) = err.as_mut() {
            let _ = s.take(1 << 16).read_to_end(&mut e);
        }
        (o, e)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if started.elapsed() > Duration::from_secs(90) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break None,
        }
    };
    let (out, err) = reader.join().unwrap_or_default();
    let Some(status) = status else { return Fetch::Failed("agy took too long".into()) };
    let text = String::from_utf8_lossy(&out);
    let said = format!("{text}{}", String::from_utf8_lossy(&err)).to_ascii_lowercase();
    if !status.success() {
        if said.contains("sign in") || said.contains("not signed in") || said.contains("log in") {
            return Fetch::SignedOut;
        }
        return Fetch::Failed("agy didn't report usage".into());
    }
    match parse(&text, now) {
        Some(u) => Fetch::Got(u),
        None => Fetch::Failed("agy's report had no limits".into()),
    }
}

/// One of agy's model groups (Gemini, or Claude and GPT) with its own 5-hour and weekly limits.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub usage: ClaudeUsage,
}

/// A short name for a group's dial.
fn short(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    if n.contains("gemini") {
        "Gemini".into()
    } else if n.contains("claude") || n.contains("gpt") {
        "Claude + GPT".into()
    } else {
        let n = name.trim().trim_end_matches(" models").trim_end_matches(" Models");
        n.chars().take(18).collect()
    }
}

/// Each model group's 5-hour and weekly limits, in agy's order.
pub fn parse(text: &str, now: Time) -> Option<Vec<Group>> {
    let v: Value = serde_json::from_str(text.trim()).ok()?;
    if let Some(status) = v.get("status").and_then(Value::as_str) {
        if status != "SUCCESS" {
            return None;
        }
    }
    let data = match v.get("command") {
        Some(c) if c.get("name").and_then(Value::as_str) == Some("usage") => c.get("data")?,
        Some(_) => return None,
        None => &v,
    };
    let mut out: Vec<Group> = Vec::new();
    for group in data.get("groups")?.as_array()? {
        let mut five: Option<UsageWindow> = None;
        let mut week: Option<UsageWindow> = None;
        for b in group.get("buckets").and_then(Value::as_array).into_iter().flatten() {
            let field = |snake: &str, camel: &str| b.get(snake).or_else(|| b.get(camel)).cloned();
            let Some(left) = field("remaining_fraction", "remainingFraction").and_then(|f| f.as_f64()) else { continue };
            if !(0.0..=1.0).contains(&left) {
                continue;
            }
            let minutes = match b.get("window").and_then(Value::as_str).unwrap_or("") {
                "5h" | "five_hour" | "fiveHour" => 300,
                "weekly" | "week" | "7d" => 10080,
                _ => continue,
            };
            let resets = field("reset_time", "resetTime")
                .and_then(|t| t.as_str().map(str::to_string))
                .and_then(|t| iso_date(&t))
                .filter(|t| *t > 0.0);
            let w = UsageWindow::new((1.0 - left) * 100.0, Some(minutes), resets);
            // Several buckets of one kind in a group: the one closest to its limit.
            let slot = if minutes == 300 { &mut five } else { &mut week };
            if slot.as_ref().map_or(true, |s| w.used_percent > s.used_percent) {
                *slot = Some(w);
            }
        }
        if five.is_none() && week.is_none() {
            continue;
        }
        let raw = group.get("name").or_else(|| group.get("display_name")).and_then(Value::as_str).unwrap_or("Models");
        let name = short(raw);
        let usage = ClaudeUsage { limited_until: None, five_hour: five, weekly: week }.current(now);
        match out.iter_mut().find(|g| g.name == name) {
            Some(g) => g.usage = tighter(&g.usage, &usage),
            None => out.push(Group { name, usage }),
        }
        if out.len() == 4 {
            break;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn tighter(a: &ClaudeUsage, b: &ClaudeUsage) -> ClaudeUsage {
    let pick = |x: &Option<UsageWindow>, y: &Option<UsageWindow>| match (x, y) {
        (Some(x), Some(y)) => Some(if y.used_percent > x.used_percent { y.clone() } else { x.clone() }),
        (x, y) => x.clone().or_else(|| y.clone()),
    };
    ClaudeUsage { limited_until: None, five_hour: pick(&a.five_hour, &b.five_hour), weekly: pick(&a.weekly, &b.weekly) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
        {"name":"Gemini Models","buckets":[
            {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.86,"reset_time":"2026-09-17T18:40:27Z"},
            {"id":"gemini-5h","window":"5h","remaining_fraction":0.95,"reset_time":"2026-09-13T03:48:04Z"}]},
        {"name":"Claude and GPT models","buckets":[
            {"id":"3p-weekly","window":"weekly","remaining_fraction":0.89},
            {"id":"3p-5h","window":"5h","remainingFraction":0.40,"resetTime":"2026-09-13T05:29:19Z"}]}]}}}"#;

    #[test]
    fn keeps_each_model_group_apart() {
        let g = parse(REPORT, 0.0).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].name, "Gemini");
        assert_eq!(g[0].usage.five_hour.as_ref().unwrap().percent_left(), 95);
        assert_eq!(g[0].usage.weekly.as_ref().unwrap().percent_left(), 86);
        assert!(g[0].usage.weekly.as_ref().unwrap().resets_at.is_some());
        assert_eq!(g[1].name, "Claude + GPT");
        assert_eq!(g[1].usage.five_hour.as_ref().unwrap().percent_left(), 40);
        assert_eq!(g[1].usage.weekly.as_ref().unwrap().percent_left(), 89);
    }

    /// Downloads Google's real build into Watcher's folder: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn fetches_googles_build() {
        let t = std::time::Instant::now();
        let path = fetch().expect("fetch");
        assert!(path.is_file());
        let home = dirs::home_dir().unwrap();
        let signed_out = matches!(usage(&home, crate::model::now()), Fetch::SignedOut | Fetch::Got(_));
        eprintln!("fetched in {:?} to {}", t.elapsed(), path.display());
        assert!(signed_out);
    }

    #[test]
    fn ignores_other_reports() {
        assert!(parse(r#"{"status":"ERROR","command":{"name":"usage","data":{"groups":[]}}}"#, 0.0).is_none());
        assert!(parse(r#"{"status":"SUCCESS","command":{"name":"models","data":{}}}"#, 0.0).is_none());
        assert!(parse("not json", 0.0).is_none());
    }
}
