//! Usage straight from the accounts, with the sign-in Claude Code and Codex already saved.
//!
//! Both endpoints only report limits: reading them runs no model and spends no tokens. Watcher
//! never refreshes or rewrites a sign-in, so it can't sign anyone out of their app. When a saved
//! sign-in has expired, this reports `Expired` and the panel falls back to the apps' own logs;
//! the app refreshes its sign-in the next time it's used.
//!
//! The token is read fresh for each request, sent only to its own company's server over HTTPS,
//! and never logged or stored.

use crate::model::Time;
use crate::usage::{ClaudeUsage, CodexUsage, UsageWindow};
use crate::util::iso_date;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CLAUDE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const CODEX_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const TIMEOUT: Duration = Duration::from_secs(8);
const AGENT: &str = concat!("Watcher/", env!("CARGO_PKG_VERSION"), " (usage reader)");

#[derive(Debug, Clone, PartialEq)]
pub enum Fetch<T> {
    Got(T),
    /// No saved sign-in for this app.
    SignedOut,
    /// The saved sign-in has run out. The app renews it when it's next used.
    Expired,
    /// Asked too often: try again later.
    Busy,
    Failed(String),
}

pub fn claude_credentials(home: &Path) -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) => PathBuf::from(d).join(".credentials.json"),
        None => home.join(".claude").join(".credentials.json"),
    }
}

pub fn codex_credentials(home: &Path) -> PathBuf {
    match std::env::var_os("CODEX_HOME") {
        Some(d) => PathBuf::from(d).join("auth.json"),
        None => home.join(".codex").join("auth.json"),
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .https_only(true)
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

fn get(url: &str, headers: &[(&str, &str)]) -> Result<String, Fetch<()>> {
    let mut req = agent().get(url).header("User-Agent", AGENT).header("Accept", "application/json");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut res = req.call().map_err(|e| Fetch::Failed(e.to_string()))?;
    match res.status().as_u16() {
        200 => res.body_mut().with_config().limit(1 << 20).read_to_string().map_err(|e| Fetch::Failed(e.to_string())),
        401 | 403 => Err(Fetch::Expired),
        429 => Err(Fetch::Busy),
        s => Err(Fetch::Failed(format!("HTTP {s}"))),
    }
}

fn lift<T>(f: Fetch<()>) -> Fetch<T> {
    match f {
        Fetch::Got(()) => Fetch::Failed("empty".into()),
        Fetch::SignedOut => Fetch::SignedOut,
        Fetch::Expired => Fetch::Expired,
        Fetch::Busy => Fetch::Busy,
        Fetch::Failed(e) => Fetch::Failed(e),
    }
}

// MARK: Claude

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeOauth {
    access_token: Option<String>,
    expires_at: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeCredentials {
    claude_ai_oauth: Option<ClaudeOauth>,
}

#[derive(Deserialize)]
struct ClaudeWindow {
    utilization: Option<f64>,
    utilization_precise: Option<f64>,
    resets_at: Option<String>,
}

#[derive(Deserialize)]
struct ClaudeReply {
    five_hour: Option<ClaudeWindow>,
    seven_day: Option<ClaudeWindow>,
}

pub fn parse_claude(body: &str) -> Option<ClaudeUsage> {
    let r: ClaudeReply = serde_json::from_str(body).ok()?;
    let window = |w: Option<ClaudeWindow>, minutes| {
        w.and_then(|w| {
            let used = w.utilization_precise.or(w.utilization)?;
            Some(UsageWindow::new(used.clamp(0.0, 100.0), Some(minutes), w.resets_at.as_deref().and_then(iso_date)))
        })
    };
    let usage = ClaudeUsage { limited_until: None, five_hour: window(r.five_hour, 300), weekly: window(r.seven_day, 10080) };
    (usage.five_hour.is_some() || usage.weekly.is_some()).then_some(usage)
}

pub fn claude(home: &Path, now: Time) -> Fetch<ClaudeUsage> {
    claude_at(&claude_credentials(home), now)
}

/// The same, from a sign-in saved somewhere else, such as an account linked in Tracking.
pub fn claude_at(credentials: &Path, now: Time) -> Fetch<ClaudeUsage> {
    let Ok(text) = std::fs::read_to_string(credentials) else { return Fetch::SignedOut };
    let Some(oauth) = serde_json::from_str::<ClaudeCredentials>(&text).ok().and_then(|c| c.claude_ai_oauth) else {
        return Fetch::SignedOut;
    };
    let Some(token) = oauth.access_token.filter(|t| !t.is_empty()) else { return Fetch::SignedOut };
    // Milliseconds. A minute's margin, so a request isn't sent with a token about to lapse.
    if oauth.expires_at.is_some_and(|ms| ms / 1000.0 < now + 60.0) {
        return Fetch::Expired;
    }
    let auth = format!("Bearer {token}");
    match get(CLAUDE_URL, &[("Authorization", &auth), ("anthropic-beta", "oauth-2025-04-20")]) {
        Ok(body) => parse_claude(&body).map_or_else(|| Fetch::Failed("unreadable reply".into()), Fetch::Got),
        Err(f) => lift(f),
    }
}

// MARK: Codex

#[derive(Deserialize)]
struct CodexTokens {
    access_token: Option<String>,
    account_id: Option<String>,
}

#[derive(Deserialize)]
struct CodexAuth {
    tokens: Option<CodexTokens>,
}

#[derive(Deserialize)]
struct CodexWindow {
    used_percent: f64,
    limit_window_seconds: Option<i64>,
    reset_at: Option<f64>,
}

#[derive(Deserialize)]
struct CodexLimit {
    #[serde(default)]
    limit_reached: bool,
    primary_window: Option<CodexWindow>,
    secondary_window: Option<CodexWindow>,
}

#[derive(Deserialize)]
struct CodexReply {
    rate_limit: Option<CodexLimit>,
}

pub fn parse_codex(body: &str, now: Time) -> Option<CodexUsage> {
    let limit = serde_json::from_str::<CodexReply>(body).ok()?.rate_limit?;
    let window = |w: CodexWindow| {
        UsageWindow::new(w.used_percent.clamp(0.0, 100.0), w.limit_window_seconds.map(|s| s / 60), w.reset_at.filter(|t| *t > 0.0))
    };
    Some(CodexUsage {
        primary: window(limit.primary_window?),
        secondary: limit.secondary_window.map(window),
        limit_reached: limit.limit_reached,
        recorded_at: now,
    })
}

pub fn codex(home: &Path, now: Time) -> Fetch<CodexUsage> {
    codex_at(&codex_credentials(home), now)
}

/// The same, from a sign-in saved somewhere else, such as an account linked in Tracking.
pub fn codex_at(credentials: &Path, now: Time) -> Fetch<CodexUsage> {
    let Ok(text) = std::fs::read_to_string(credentials) else { return Fetch::SignedOut };
    // An API key sign-in has no plan limits to show.
    let Some(tokens) = serde_json::from_str::<CodexAuth>(&text).ok().and_then(|a| a.tokens) else { return Fetch::SignedOut };
    let Some(token) = tokens.access_token.filter(|t| !t.is_empty()) else { return Fetch::SignedOut };
    if jwt_expiry(&token).is_some_and(|exp| exp < now + 60.0) {
        return Fetch::Expired;
    }
    let auth = format!("Bearer {token}");
    let mut headers = vec![("Authorization", auth.as_str())];
    if let Some(a) = tokens.account_id.as_deref().filter(|a| !a.is_empty()) {
        headers.push(("ChatGPT-Account-Id", a));
    }
    match get(CODEX_URL, &headers) {
        Ok(body) => parse_codex(&body, now).map_or_else(|| Fetch::Failed("unreadable reply".into()), Fetch::Got),
        Err(f) => lift(f),
    }
}

/// When a JWT stops being valid, from its `exp`. Read only to skip a request bound to fail:
/// nothing here trusts the token, the server checks it.
fn jwt_expiry(token: &str) -> Option<f64> {
    jwt_claims(token)?.get("exp")?.as_f64()
}

/// A JWT's claims, unchecked. Only for showing which account it is.
fn jwt_claims(token: &str) -> Option<serde_json::Value> {
    let payload = token.split('.').nth(1)?;
    let mut bits: u32 = 0;
    let mut count = 0;
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    for c in payload.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = (bits << 6) | v as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    serde_json::from_slice::<serde_json::Value>(&out).ok()
}

// MARK: Which account

/// Claude Code's settings file for a config folder: `~/.claude.json` for the usual one, or
/// `.claude.json` inside a folder set with CLAUDE_CONFIG_DIR.
pub fn claude_settings(home: &Path, dir: Option<&Path>) -> PathBuf {
    match dir.map(Path::to_path_buf).or_else(|| std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from)) {
        Some(d) => d.join(".claude.json"),
        None => home.join(".claude.json"),
    }
}

/// The email of the Claude account a settings file was signed in with.
pub fn claude_email(settings: &Path) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(settings).ok()?).ok()?;
    let e = v.get("oauthAccount")?.get("emailAddress")?.as_str()?.trim();
    (!e.is_empty()).then(|| e.to_string())
}

/// The email of the ChatGPT account a Codex sign-in belongs to, from its ID token.
pub fn codex_email(credentials: &Path) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(credentials).ok()?).ok()?;
    let token = v.get("tokens")?.get("id_token")?.as_str()?;
    let e = jwt_claims(token)?.get("email")?.as_str()?.trim().to_string();
    (!e.is_empty()).then_some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_jwt_expiry() {
        // {"exp":1793400124,"sub":"x"}
        let t = "eyJhbGciOiJub25lIn0.eyJleHAiOjE3OTM0MDAxMjQsInN1YiI6IngifQ.sig";
        assert_eq!(jwt_expiry(t), Some(1793400124.0));
        assert_eq!(jwt_expiry("nope"), None);
    }

    #[test]
    fn reads_account_emails() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join(".claude.json");
        std::fs::write(&settings, r#"{"oauthAccount":{"emailAddress":"a@example.com"}}"#).unwrap();
        assert_eq!(claude_email(&settings).as_deref(), Some("a@example.com"));
        // {"email":"b@example.com"}
        let auth = dir.path().join("auth.json");
        std::fs::write(&auth, r#"{"tokens":{"id_token":"x.eyJlbWFpbCI6ImJAZXhhbXBsZS5jb20ifQ.y"}}"#).unwrap();
        assert_eq!(codex_email(&auth).as_deref(), Some("b@example.com"));
        assert_eq!(claude_email(&dir.path().join("none")), None);
    }

    #[test]
    fn reads_claude_reply() {
        let body = r#"{"five_hour":{"utilization":40.0,"utilization_precise":39.4,"resets_at":"2026-12-23T13:10:00+00:00"},
            "seven_day":{"utilization":23.0,"resets_at":"2026-12-27T02:00:00+00:00"},"seven_day_opus":null,"extra":1}"#;
        let u = parse_claude(body).unwrap();
        assert_eq!(u.five_hour.as_ref().unwrap().used_percent, 39.4);
        assert_eq!(u.weekly.as_ref().unwrap().minutes, Some(10080));
        assert!(u.weekly.as_ref().unwrap().resets_at.is_some());
        assert!(parse_claude(r#"{"five_hour":null,"seven_day":null}"#).is_none());
    }

    #[test]
    fn reads_codex_reply() {
        let body = r#"{"plan_type":"plus","rate_limit":{"allowed":true,"limit_reached":false,
            "primary_window":{"used_percent":12,"limit_window_seconds":18000,"reset_after_seconds":100,"reset_at":1798020000},
            "secondary_window":{"used_percent":3,"limit_window_seconds":604800,"reset_after_seconds":9,"reset_at":1798500000}},"credits":null}"#;
        let u = parse_codex(body, 1.0).unwrap();
        assert_eq!(u.primary.minutes, Some(300));
        assert_eq!(u.secondary.as_ref().unwrap().name(), "Weekly");
        assert_eq!(u.primary.resets_at, Some(1798020000.0));
        assert!(parse_codex(r#"{"plan_type":"free","rate_limit":null}"#, 1.0).is_none());
    }

    #[test]
    fn no_sign_in_is_signed_out() {
        let dir = tempfile::tempdir().unwrap();
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        std::env::remove_var("CODEX_HOME");
        assert_eq!(claude(dir.path(), 0.0), Fetch::SignedOut);
        assert_eq!(codex(dir.path(), 0.0), Fetch::SignedOut);
    }

    #[test]
    fn an_expired_claude_sign_in_sends_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        std::fs::write(dir.path().join(".claude/.credentials.json"), r#"{"claudeAiOauth":{"accessToken":"x","expiresAt":1000}}"#).unwrap();
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        assert_eq!(claude(dir.path(), 5000.0), Fetch::Expired);
    }
}
