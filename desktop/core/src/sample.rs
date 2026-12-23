//! Made-up sessions matching the approved design. Used by `--sample`.
use crate::model::*;

pub fn sample_rows(now: Time) -> Vec<Row> {
    let row = |app, title: &str, project: &str, branch: Option<&str>, state, minutes: f64, summary: Option<&str>| {
        let mut r = Row::new(SessionKey::new(app, title), title, project, state, now - minutes * 60.0);
        r.branch = branch.map(str::to_string);
        r.summary = summary.map(str::to_string);
        r
    };
    use AgentApp::*;
    vec![
        row(Claude, "Booking time edit", "bookings", None, SessionState::needs(Reason::Question), 3.0, None),
        row(Codex, "Avatar screen PR review", "arcade", None, SessionState::ready(), 120.0, Some("Left two comments on the pull request")),
        row(Claude, "Online players logs", "arcade", Some("fix/player-logs"), SessionState::ready(), 60.0, Some("Found the cause, fix not applied yet")),
        row(Codex, "Cosmetic assets PR", "arcade", None, SessionState::ready(), 20.0, Some("Opened the PR, tests pass")),
        row(Claude, "FPS regression", "arcade", Some("claude/practical-almeida-9a89a6"), SessionState::Running, 4.0, None),
        row(Codex, "Services navigation overflow", "bookings", None, SessionState::Running, 12.0, None),
    ]
}
