//! Ported from Tests/WatcherCoreTests (RecentSessionsTests, DesktopSessionTests, ListTests).
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::PathBuf;
use watcher_core::sessions::{codex_cloud_link, session_link};
use watcher_core::util::one_line;
use watcher_core::*;

const CODEX_ID: &str = "01a1d3f7-0e8c-7180-b30f-6da3da0e83af";
const CLOCK: f64 = 1_800_000_000.0;

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        Home { dir: tempfile::tempdir().unwrap() }
    }
    fn url(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }
    fn paths(&self) -> Paths {
        let h = self.url();
        Paths::with(&h, &h.join(".config"), &h.join("Watcher"))
    }
    fn write(&self, path: &str, text: &str) {
        let file = self.url().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    fn execute(&self, path: &str, sql: &str) {
        let file = self.url().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        Connection::open(file).unwrap().execute_batch(sql).unwrap();
    }
    fn claude(&self, id: &str, status: &str, extra: &str, entrypoint: &str, pid: i64, archived: bool, activity: i64, detail: &str) {
        self.write(&format!(".claude/sessions/{id}.json"), &format!(
            r#"{{"pid":{pid},"sessionId":"{id}","hostSessionId":"local_{id}","entrypoint":"{entrypoint}","cwd":"/x/tree","status":"{status}","statusUpdatedAt":1799999990000{extra}}}"#));
        self.write(&format!(".config/Claude/claude-code-sessions/a/b/local_{id}.json"), &format!(
            r#"{{"title":"Title {id}","originCwd":"/x/arcade","isArchived":{archived},"lastActivityAt":{activity},"turnWrapUp":{{"description":"**Fixed**\n- it"}}{detail}}}"#));
    }
    fn simple(&self, id: &str, status: &str, extra: &str, detail: &str) {
        self.claude(id, status, extra, "claude-desktop", std::process::id() as i64, false, 1_799_999_000_000, detail);
    }
    fn codex(&self, lines: &[String]) {
        self.write(".codex/log.jsonl", &(lines.join("\n") + "\n"));
        let log = self.url().join(".codex/log.jsonl");
        let log = log.to_string_lossy();
        self.execute(".codex/state_5.sqlite", &format!(
            "CREATE TABLE threads(id, name, title, cwd, rollout_path, updated_at INTEGER, source, archived INTEGER);
             INSERT INTO threads VALUES('{CODEX_ID}', NULL, 'Thread', '/x/bookings', '{log}', 1799999000, 'vscode', 0);
             INSERT INTO threads VALUES('helper', NULL, 'Helper', '/x', '{log}', 1799999001, '{{\"subagent\":1}}', 0);
             INSERT INTO threads VALUES('old', NULL, 'Old', '/x', '{log}', 1799999002, 'vscode', 1);"));
    }
    fn cloud(&self, active: Option<&str>, seen: f64) {
        self.execute(".codex/sqlite/codex.db", &format!(
            "CREATE TABLE active_chat_turns(thread_id, observed_at_ms INTEGER);
             CREATE TABLE local_thread_catalog(thread_id, display_title, source_updated_at REAL, source_kind, conversation_origin, missing_candidate INTEGER);
             INSERT INTO local_thread_catalog VALUES('{CODEX_ID}', 'Cloud work', 1799999000.5, 'chatgpt', 'tpp', 0);
             INSERT INTO local_thread_catalog VALUES('chat', 'Ordinary chat', 1799999001, 'chatgpt', NULL, 0);
             INSERT INTO local_thread_catalog VALUES('gone', 'Deleted', 1799999002, 'chatgpt', 'tpp', 1);
             INSERT INTO local_thread_catalog VALUES('local', 'Local', 1799999003, 'vscode', NULL, 0);
             {}",
            active.map(|a| format!("INSERT INTO active_chat_turns VALUES('{a}', {})", (seen * 1000.0) as i64)).unwrap_or_default()));
    }
    fn cloud_turn(&self, started: f64, id: &str) {
        let expires = ((started + 4.0 * 3600.0) * 1000.0) as i64;
        self.execute(".codex/.codex-global-state.sqlite", &format!(
            r#"CREATE TABLE settings(scope, key, value);
               INSERT INTO settings VALUES('owner', 'chatgpt-conversation-resume-tokens-v1',
                 json_object(json_array('["user","account"]', '{id}'), json_object('expiresAtMs', {expires}, 'token', 'x')));"#));
    }
    /// Running programs and local runners belong to this computer, not the test, so they stay off.
    fn reader(&self, limit: Option<usize>) -> RecentSessions {
        let mut r = RecentSessions::new(self.paths(), limit, None);
        r.tracking.set_source(Source::OtherAgents, false);
        r.tracking.set_source(Source::LocalModels, false);
        r
    }
    fn rows(&self, limit: Option<usize>) -> Vec<Row> {
        self.reader(limit).rows(now())
    }
}

fn by_id(rows: Vec<Row>) -> HashMap<String, Row> {
    rows.into_iter().map(|r| (r.id.id.clone(), r)).collect()
}

fn marker(kind: &str, extra: &str) -> String {
    format!(r#"{{"timestamp":"2026-12-15T08:20:33.361Z","type":"event_msg","payload":{{"type":"{kind}"{extra}}}}}"#)
}

fn ready() -> SessionState {
    SessionState::ready()
}

#[test]
fn claude_states() {
    let home = Home::new();
    let me = std::process::id() as i64;
    home.simple("busy", "busy", "", "");
    home.simple("ask", "waiting", r#","waitingFor":"input needed""#, "");
    home.simple("idle", "idle", "", "");
    home.claude("cli", "busy", "", "cli", me, false, 1_799_999_000_000, "");
    home.claude("gone", "busy", "", "claude-desktop", 99_999_999, false, 1_799_999_000_000, "");
    home.claude("archived", "idle", "", "claude-desktop", me, true, 1_799_999_000_000, "");
    home.write(".claude/sessions/broken.json", "{");
    let rows = by_id(home.rows(None));
    let mut keys: Vec<_> = rows.keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["ask", "busy", "cli", "idle"]);
    // Claude Code in a terminal: reported, but there's nothing to open.
    assert_eq!(rows["cli"].state, SessionState::Running);
    assert_eq!(rows["cli"].title, "tree");
    assert!(rows["cli"].via.is_some());
    assert_eq!(rows["cli"].link, None);
    let mut desktop_only = home.reader(None);
    desktop_only.tracking.set_source(Source::ClaudeElsewhere, false);
    let mut keys: Vec<_> = by_id(desktop_only.rows(now())).into_keys().collect();
    keys.sort();
    assert_eq!(keys, ["ask", "busy", "idle"]);
    assert_eq!(rows["busy"].state, SessionState::Running);
    assert_eq!(rows["ask"].state, SessionState::needs(Reason::Question));
    assert_eq!(rows["idle"].state, ready());
    assert_eq!(rows["idle"].detail().as_deref(), Some("Fixed it"));
    assert_eq!(rows["idle"].title, "Title idle");
    assert_eq!(rows["idle"].project, "arcade");
    assert_eq!(rows["idle"].since, 1_799_999_000.0);
    assert_eq!(rows["idle"].link.as_deref(), Some("claude://claude.ai/epitaxy/local_idle"));
}

fn saved(summary: &str, message: &str) -> String {
    format!(r#","lastAssistantUuid":"m1","postTurnSummaryFor":"{message}","postTurnSummary":{{{summary}}}"#)
}

#[test]
fn claude_turn_ending_with_a_question_needs_you() {
    let home = Home::new();
    home.simple("asks", "idle", "", &saved(r#""asks_user":true"#, "m1"));
    home.simple("busy", "busy", "", &saved(r#""asks_user":true"#, "m1"));
    home.simple("older", "idle", "", &saved(r#""asks_user":true"#, "m0"));
    home.simple("blocked", "idle", "", &saved(r#""status_category":"blocked","needs_action":"which one.""#, "m1"));
    let rows = by_id(home.rows(Some(4)));
    assert_eq!(rows["asks"].detail().as_deref(), Some("Waiting for your answer"));
    assert!(rows["asks"].can_be_done());
    assert_eq!(rows["asks"].since, 1_799_999_000.0);
    assert_eq!(rows["busy"].state, SessionState::Running);
    assert_eq!(rows["older"].state, ready());
    assert_eq!(rows["blocked"].state, ready());
}

#[test]
fn claude_usage_limit_needs_you() {
    fn stopped(resets: Option<i64>, last: &str) -> String {
        let limit = resets.map(|r| format!(r#","priorErrorMark":{{"planLimit":{{"limit":"five_hour","resetsAt":{r}}}}}"#)).unwrap_or_default();
        format!(r#","error":"You've hit your 5-hour limit","errorRows":{{"uuids":["m1","m2"]}},"lastAssistantUuid":"{last}""#) + &limit
    }
    let home = Home::new();
    home.simple("waiting", "idle", "", &stopped(Some(1_800_003_600_000), "m2"));
    home.simple("reset", "idle", "", &stopped(Some(1_799_996_400_000), "m2"));
    home.simple("resumed", "idle", "", &stopped(Some(1_800_003_600_000), "m3"));
    home.simple("busy", "busy", "", &stopped(Some(1_800_003_600_000), "m2"));
    home.simple("failed", "idle", "", &stopped(None, "m2"));
    let snapshot = home.reader(None).snapshot(CLOCK);
    let rows = by_id(snapshot.rows);
    assert_eq!(rows["waiting"].state, SessionState::needs(Reason::Limit { resets: Some(1_800_003_600.0) }));
    assert!(rows["waiting"].can_be_done());
    assert_eq!(rows["reset"].state, SessionState::needs(Reason::Limit { resets: None }));
    assert_eq!(rows["reset"].detail().as_deref(), Some("Stopped at the usage limit"));
    assert_eq!(rows["resumed"].state, ready());
    assert_eq!(rows["busy"].state, SessionState::Running);
    assert_eq!(rows["failed"].state, SessionState::needs(Reason::Error));
}

fn question(last: &str, summary_for: &str) -> String {
    format!(r#","lastAssistantUuid":"{last}","postTurnSummaryFor":"{summary_for}","postTurnSummary":{{"asks_user":true}}"#)
}

#[test]
fn claude_question_survives_closure_and_restart() {
    let home = Home::new();
    let file = home.url().join("Watcher/reviews.json");
    home.simple("question", "idle", "", &question("m1", "m1"));
    let mut reader = RecentSessions::new(home.paths(), None, Some(file.clone()));
    assert_eq!(reader.rows(now())[0].state, SessionState::needs(Reason::Reply));
    std::fs::remove_file(home.url().join(".claude/sessions/question.json")).unwrap();
    assert_eq!(reader.rows(now())[0].state, SessionState::needs(Reason::Reply));
    let restarted = RecentSessions::new(home.paths(), None, Some(file)).rows(now());
    assert_eq!(restarted[0].state, SessionState::needs(Reason::Reply));
}

#[test]
fn claude_question_requires_matching_message_ids() {
    let home = Home::new();
    home.simple("missing", "idle", "", r#","postTurnSummary":{"asks_user":true}"#);
    home.simple("empty", "idle", "", &question("", ""));
    home.simple("blank", "idle", "", &question(" ", " "));
    home.simple("different", "idle", "", &question("m2", "m1"));
    let rows = home.rows(None);
    assert_eq!(rows.len(), 4);
    for row in rows {
        assert_eq!(row.state, ready(), "{}", row.id.id);
    }
}

#[test]
fn only_finished_claude_questions_can_be_dismissed() {
    let home = Home::new();
    home.simple("ask", "waiting", r#","waitingFor":"input needed""#, &question("m1", "m1"));
    home.simple("permission", "waiting", r#","waitingFor":"tool approval""#, &question("m1", "m1"));
    home.simple("finished", "idle", "", &question("m1", "m1"));
    home.simple("running", "busy", "", &question("m1", "m1"));
    let mut reader = home.reader(None);
    let marks = home.url().join("Watcher/done.json");
    let t = now();
    let mut list = SessionList::new(reader.rows(t), Some(marks.clone()));
    assert_eq!(list.spoken_summary(), "3 needs you, 1 running");
    assert_eq!(list.model().needs_you.last().unwrap().id.id, "finished");
    let others: Vec<Row> = list.model().needs_you.iter().filter(|r| r.id.id != "finished").cloned().collect();
    for row in others {
        assert!(!row.can_be_done());
        list.mark_done(&row.id, row.since, t);
    }
    assert_eq!(list.model().needs_you.len(), 3);
    let reply = list.model().needs_you.last().unwrap().clone();
    list.mark_done(&reply.id, reply.since, t);
    assert_eq!(list.spoken_summary(), "2 needs you, 1 running");
    list.undo_done(t);
    assert_eq!(list.model().needs_you.last(), Some(&reply));
    list.mark_done(&reply.id, reply.since, t);
    let mut reopened = SessionList::new(reader.rows(t), Some(marks));
    assert_eq!(reopened.model().needs_you.len(), 2);
    home.simple("finished", "busy", "", &question("m1", "m1"));
    reopened.update(reader.snapshot(t), t);
    assert_eq!(reopened.spoken_summary(), "2 needs you, 2 running");
}

#[test]
fn keeps_only_the_latest_finished() {
    let home = Home::new();
    let me = std::process::id() as i64;
    for n in 1..=5 {
        home.claude(&format!("s{n}"), "idle", "", "claude-desktop", me, false, 1_799_999_000_000 + n, "");
    }
    home.simple("busy", "busy", "", "");
    let mut ids: Vec<String> = home.rows(Some(2)).into_iter().map(|r| r.id.id).collect();
    ids.sort();
    assert_eq!(ids, ["busy", "s4", "s5"]);
}

#[test]
fn codex_finished() {
    let home = Home::new();
    home.codex(&[
        marker("task_started", ""),
        marker("task_complete", r#","last_agent_message":"All done""#),
        r#"{"type":"other","payload":{"text":"\"payload\":{\"type\":\"task_started\""}}"#.into(),
    ]);
    let rows = home.rows(None);
    assert_eq!(rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Thread"]);
    assert_eq!(rows[0].state, ready());
    assert_eq!(rows[0].detail().as_deref(), Some("All done"));
    assert_eq!(rows[0].link.as_deref(), Some(format!("codex://threads/{CODEX_ID}").as_str()));
}

#[test]
fn codex_running_and_stopped() {
    let running = Home::new();
    running.codex(&[marker("task_complete", ""), marker("task_started", "")]);
    assert_eq!(running.rows(None)[0].state, SessionState::Running);
    let stopped = Home::new();
    stopped.codex(&[marker("task_started", ""), marker("turn_aborted", "")]);
    assert_eq!(stopped.rows(None)[0].state, SessionState::stopped());
}

#[test]
fn imported_codex_threads_are_hidden() {
    let home = Home::new();
    home.codex(&[marker("task_complete", "")]);
    home.write(".codex/external_agent_session_imports.json", &format!(r#"{{"records":[{{"imported_thread_id":"{CODEX_ID}"}}]}}"#));
    assert!(home.rows(None).is_empty());
}

#[test]
fn codex_cloud_chats() {
    let finished = Home::new();
    finished.cloud(None, now());
    let rows = finished.rows(None);
    assert_eq!(rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Cloud work"]);
    assert_eq!(rows[0].state, ready());
    assert_eq!(rows[0].source(), "No repo · Codex");
    assert_eq!(rows[0].since, 1_799_999_000.5);
    assert_eq!(rows[0].link.as_deref(), Some(format!("https://chatgpt.com/c/{CODEX_ID}").as_str()));
    let running = Home::new();
    running.cloud(Some(CODEX_ID), now());
    assert_eq!(running.rows(None)[0].state, SessionState::Running);
    let leftover = Home::new();
    leftover.cloud(Some(CODEX_ID), now() - 3.0 * 3600.0);
    assert_eq!(leftover.rows(None)[0].state, ready());
    assert_eq!(codex_cloud_link("../x"), None);
}

#[test]
fn codex_cloud_turn_is_running_until_its_chat_is_saved() {
    let saved = 1_799_999_000.5;
    let rows = |started: f64, now: f64, limit: usize| {
        let home = Home::new();
        home.cloud(None, now);
        home.cloud_turn(started, CODEX_ID);
        home.reader(Some(limit)).rows(now)
    };
    let start = saved + 60.0;
    let running = rows(start, start + 30.0, 4);
    assert_eq!(running.iter().map(|r| r.state.clone()).collect::<Vec<_>>(), [SessionState::Running]);
    assert!((running[0].since - start).abs() < 0.01);
    assert_eq!(rows(start, start + 30.0, 0)[0].state, SessionState::Running);
    assert_eq!(rows(saved - 60.0, start, 4)[0].state, ready());
    assert_eq!(rows(start, start + 5.0 * 3600.0, 4)[0].state, ready());
}

#[test]
fn new_codex_cloud_chat_shows_before_codex_lists_it() {
    let new_id = "6b2187ab-9308-83ed-ae7f-3ee1a9e5a092";
    let start = 1_799_999_100.0;
    let running = |id: &str| {
        let home = Home::new();
        home.cloud(None, start);
        home.cloud_turn(start, id);
        home.reader(None).rows(start + 30.0).into_iter().filter(|r| r.state == SessionState::Running).collect::<Vec<_>>()
    };
    let new = running(new_id);
    assert_eq!(new.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["New Codex chat"]);
    assert_eq!(new[0].link.as_deref(), Some(format!("https://chatgpt.com/c/{new_id}").as_str()));
    assert!(running("chat").is_empty());
    assert!(running("gone").is_empty());
}

#[test]
fn missing_files_give_no_rows() {
    let home = Home::new();
    let snapshot = home.reader(None).snapshot(now());
    assert!(snapshot.rows.is_empty());
    assert_eq!(snapshot.warnings, [SessionWarning::Missing]);
}

#[test]
fn bad_ids_have_no_link() {
    assert_eq!(session_link(&SessionKey::new(AgentApp::Claude, "a"), None), None);
    assert_eq!(session_link(&SessionKey::new(AgentApp::Claude, "a"), Some("local_a/../new")), None);
    assert_eq!(session_link(&SessionKey::new(AgentApp::Codex, "../x"), None), None);
    assert_eq!(session_link(&SessionKey::new(AgentApp::Cursor, "local"), Some("bc-bad&extra=1")), None);
}

#[test]
fn one_line_is_clean() {
    assert_eq!(one_line("**Done**\n\n- fixed `x` 👩‍👩‍👧", 200), "Done fixed x 👩‍👩‍👧");
    let cut = one_line(&"😀".repeat(300), 200);
    assert_eq!(cut.chars().count(), 200);
    assert!(cut.ends_with('…'));
}

const CURSOR_DB: &str = ".config/Cursor/User/globalStorage/state.vscdb";
const GOOGLE_DB: &str = ".gemini/antigravity/conversation_summaries.db";

fn cursor(home: &Home) {
    home.execute(CURSOR_DB, r#"
        CREATE TABLE composerHeaders (composerId TEXT PRIMARY KEY, createdAt, lastUpdatedAt, isArchived, isSubagent, value);
        CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value);
        INSERT INTO composerHeaders VALUES
          ('same', 1799999900000, 1799999990000, 0, 0, '{"name":"Build","workspaceIdentifier":{"uri":{"path":"/tmp/Farm"}}}'),
          ('plan', 1799999990000, NULL, 0, 0, '{"hasPendingPlan":true}'),
          ('blocked', 1799999990000, NULL, 0, 0, '{"hasBlockingPendingActions":true}'),
          ('done', 1799999990000, NULL, 0, 0, '{"createdFromBackgroundAgent":{"bcId":"bc-11111111-2222-3333-4444-555555555555"}}'),
          ('archived', 1799999990000, NULL, 1, 0, '{"hasPendingPlan":true}'),
          ('child', 1799999990000, NULL, 0, 1, '{"hasPendingPlan":true}'),
          ('draft', 1799999990000, NULL, 0, 0, '{"isDraft":true,"hasPendingPlan":true}'),
          ('chat', 1799999990000, NULL, 0, 0, '{"unifiedMode":"chat","hasPendingPlan":true}'),
          ('old', 1700000000000, NULL, 0, 0, '{"hasPendingPlan":true}');
        INSERT INTO cursorDiskKV VALUES
          ('composerData:same','{"status":"generating"}'),
          ('composerData:blocked','{"status":"generating"}'),
          ('composerData:done','{"status":"completed"}');"#);
}

#[test]
fn cursor_reports_agent_states_and_filters_history() {
    let home = Home::new();
    cursor(&home);
    let mut reader = home.reader(None);
    let snapshot = reader.snapshot(CLOCK);
    assert!(snapshot.warnings.is_empty(), "{:?}", snapshot.warnings);
    let rows = by_id(snapshot.rows);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows["same"].state, SessionState::Running);
    assert_eq!(rows["same"].source(), "Farm · Cursor");
    assert_eq!(rows["same"].link, None);
    assert_eq!(rows["blocked"].state, SessionState::needs(Reason::Decision));
    assert!(!rows["blocked"].can_be_done());
    assert_eq!(rows["plan"].state, SessionState::needs(Reason::Plan));
    assert_eq!(rows["done"].state, ready());
    assert_eq!(rows["done"].link.as_deref(), Some("cursor://anysphere.cursor-deeplink/background-agent?bcId=bc-11111111-2222-3333-4444-555555555555"));
    home.execute(CURSOR_DB, r#"UPDATE cursorDiskKV SET value = '{"status":"aborted"}' WHERE key='composerData:same'"#);
    let refreshed = by_id(reader.rows(CLOCK));
    assert_eq!(refreshed["same"].state, SessionState::stopped());
}

#[test]
fn antigravity_reads_summary_metadata() {
    let home = Home::new();
    home.execute(GOOGLE_DB, r#"
        CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title, last_modified_time,
            workspace_uris, status, parent_conversation_id, nesting_depth, killed, not_fully_idle);
        INSERT INTO conversation_summaries VALUES
          ('same','Test', '2027-01-15 07:59:55.123456789+00:00','["file:///tmp/Pixel%20Farm"]','CASCADE_RUN_STATUS_IDLE','',0,0,0),
          ('waiting','Approve',1799999999000,NULL,'CASCADE_RUN_STATUS_WAITING_FOR_USER','',0,0,0),
          ('run','Work',1799999999,NULL,'CASCADE_RUN_STATUS_RUNNING','',0,0,0),
          ('stop','Stop',1799999999,NULL,'CASCADE_RUN_STATUS_IDLE','',0,1,0),
          ('child','Child',1799999999,NULL,'CASCADE_RUN_STATUS_RUNNING','same',1,0,0),
          ('old','Old',1700000000,NULL,'CASCADE_RUN_STATUS_IDLE',NULL,0,0,0);"#);
    let snapshot = home.reader(None).snapshot(CLOCK);
    assert!(snapshot.warnings.is_empty(), "{:?}", snapshot.warnings);
    let rows = by_id(snapshot.rows);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows["same"].state, ready());
    assert_eq!(rows["same"].source(), "Pixel Farm · Antigravity");
    assert!((rows["same"].since - CLOCK + 4.877).abs() < 0.001, "{}", rows["same"].since);
    assert_eq!(rows["waiting"].state, SessionState::needs(Reason::Decision));
    assert_eq!(rows["run"].state, SessionState::Running);
    assert_eq!(rows["stop"].state, SessionState::stopped());
}

// MARK: List

fn row(id: &str, state: SessionState, minutes: f64) -> Row {
    Row::new(SessionKey::new(AgentApp::Codex, id), id, "p", state, CLOCK - minutes * 60.0)
}

fn snap(rows: Vec<Row>) -> SessionSnapshot {
    SessionSnapshot { rows, ..Default::default() }
}

#[test]
fn done_survives_refresh_until_something_new_happens() {
    let old = row("a", ready(), 5.0);
    let mut list = SessionList::new(vec![old.clone()], None);
    assert!(list.mark_done(&old.id, old.since, CLOCK));
    list.update(snap(vec![old.clone()]), CLOCK);
    assert!(list.model().is_empty());
    assert_eq!(list.undoable(CLOCK), Some(&old));
    assert_eq!(list.undoable(CLOCK + 6.0), None);
    list.update(snap(vec![row("a", SessionState::Running, 1.0)]), CLOCK);
    assert_eq!(list.model().running.len(), 1);
    list.update(snap(vec![old.clone()]), CLOCK);
    assert_eq!(list.model().ready, [old]);
}

#[test]
fn late_saved_times_do_not_bring_done_back() {
    let first = row("a", ready(), 5.0);
    let mut list = SessionList::new(vec![first.clone()], None);
    list.mark_done(&first.id, first.since, CLOCK);
    list.update(snap(vec![row("a", ready(), 0.1)]), CLOCK);
    assert!(list.model().is_empty());
    list.update(snap(vec![row("a", ready(), -2.0)]), CLOCK);
    assert_eq!(list.model().ready.len(), 1);
}

#[test]
fn done_survives_quitting() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x/done.json");
    let rows = vec![row("a", ready(), 5.0), row("b", ready(), 4.0)];
    let launch = || SessionList::new(rows.clone(), Some(file.clone()));
    launch().mark_done(&rows[0].id, rows[0].since, CLOCK);
    let mut second = launch();
    assert_eq!(second.model().ready, [rows[1].clone()]);
    second.mark_done(&rows[1].id, rows[1].since, CLOCK);
    second.undo_done(CLOCK);
    assert_eq!(launch().model().ready, [rows[1].clone()]);
    second.show_done_again();
    assert_eq!(launch().model().ready, [rows[1].clone(), rows[0].clone()]);
    std::fs::write(&file, "{").unwrap();
    assert_eq!(launch().model().ready.len(), 2);
}

#[test]
fn a_stale_button_cannot_dismiss_a_newer_turn() {
    let old = row("same", ready(), 5.0);
    let fresh = row("same", ready(), 1.0);
    let mut list = SessionList::new(vec![old.clone()], None);
    list.update(snap(vec![fresh.clone()]), CLOCK);
    assert!(!list.mark_done(&old.id, old.since, CLOCK));
    assert_eq!(list.model().ready, [fresh]);
    assert_eq!(list.undoable(CLOCK), None);
}

#[test]
fn completion_sound_only_for_successful_transitions() {
    let mut list = SessionList::new(vec![], None);
    let mut poll = |state: SessionState| list.update(snap(vec![row("thread", state, 1.0)]), CLOCK);
    assert!(!poll(ready()));
    assert!(!poll(SessionState::Running));
    assert!(!poll(SessionState::Running));
    assert!(poll(ready()));
    assert!(!poll(ready()));
    assert!(!poll(SessionState::needs(Reason::Reply)));
    assert!(!poll(SessionState::Running));
    assert!(poll(SessionState::needs(Reason::Reply)));
    for state in [
        SessionState::needs(Reason::Question),
        SessionState::needs(Reason::Permission { tool: None }),
        SessionState::needs(Reason::Decision),
        SessionState::needs(Reason::Error),
        SessionState::Unknown,
        SessionState::stopped(),
    ] {
        assert!(!poll(SessionState::Running));
        assert!(!poll(state));
    }
}

#[test]
fn completion_sound_catches_quick_turns_between_polls() {
    let mut list = SessionList::new(vec![], None);
    let finished = |id: &str, at: f64| {
        let mut r = row(id, ready(), 0.0);
        r.since = at;
        r
    };
    assert!(!list.update(snap(vec![finished("old", CLOCK - 5.0)]), CLOCK));
    let quick = finished("quick", CLOCK + 4.0);
    assert!(list.update(snap(vec![quick.clone(), finished("old", CLOCK - 5.0)]), CLOCK + 10.0));
    assert!(!list.update(snap(vec![quick.clone(), finished("old", CLOCK - 5.0)]), CLOCK + 20.0));
    assert!(list.update(snap(vec![quick, finished("old", CLOCK + 26.0)]), CLOCK + 30.0));
    assert!(!list.update(snap(vec![finished("backlog", CLOCK + 40.0)]), CLOCK + 300.0));
}

#[test]
fn durations() {
    for (seconds, text) in [(-5.0, "now"), (30.0, "now"), (240.0, "4m"), (5400.0, "1h"), (200_000.0, "2d")] {
        assert_eq!(short_duration(seconds), text);
    }
}

#[test]
fn claude_elsewhere_reads_its_transcript() {
    let home = Home::new();
    let me = std::process::id() as i64;
    home.write(".claude/sessions/s1.json", &format!(
        r#"{{"pid":{me},"sessionId":"s1","entrypoint":"sdk-ts","cwd":"/x/site","status":"idle","statusUpdatedAt":1799999990000}}"#));
    home.write(".claude/projects/-x-site/s1.jsonl", concat!(
        r#"{"type":"custom-title","customTitle":"Helper App"}"#, "\n",
        r#"{"type":"assistant","gitBranch":"fix-nav","message":{"model":"claude-opus-5-5","content":[]}}"#, "\n",
        r#"{"type":"last-prompt","lastPrompt":"Fix the menu"}"#, "\n"));
    let mut reader = home.reader(None);
    let snap = reader.snapshot(now());
    let row = &snap.rows[0];
    assert_eq!(row.state, ready());
    assert_eq!(row.title, "Helper App");
    assert_eq!(row.branch.as_deref(), Some("fix-nav"));
    assert_eq!(row.model.as_deref(), Some("claude-opus-5-5"));
    assert!(snap.models.contains_key("claude-opus-5-5"));
    // A model that's off hides its sessions but stays listed so it can be turned back on.
    reader.tracking.set_model("claude-opus-5-5", false);
    let snap = reader.snapshot(now());
    assert!(snap.rows.is_empty());
    assert!(snap.models.contains_key("claude-opus-5-5"));
}

#[test]
fn codex_terminal_sessions() {
    let home = Home::new();
    home.codex(&[marker("task_started", "")]);
    let log = home.url().join(".codex/log.jsonl");
    home.execute(".codex/state_5.sqlite", &format!(
        "ALTER TABLE threads ADD COLUMN model;
         INSERT INTO threads VALUES('term', NULL, 'In terminal', '/x/api', '{}', 1799999500, 'cli', 0, 'gpt-5.5');
         INSERT INTO threads VALUES('stale', NULL, 'Last month', '/x/api', '{}', 1790000000, 'exec', 0, 'gpt-5.5');",
        log.to_string_lossy(), log.to_string_lossy()));
    let rows = by_id(home.rows(None));
    assert!(rows.contains_key(CODEX_ID));
    assert!(!rows.contains_key("stale"));
    assert_eq!(rows["term"].via.as_deref(), Some("Terminal"));
    assert_eq!(rows["term"].model.as_deref(), Some("gpt-5.5"));
    assert_eq!(rows["term"].link, None);
    let mut reader = home.reader(None);
    reader.tracking.set_source(Source::CodexDesktop, false);
    let rows = by_id(reader.rows(now()));
    assert!(!rows.contains_key(CODEX_ID));
    assert!(rows.contains_key("term"));
}

#[test]
fn an_open_question_in_the_transcript_needs_you() {
    let home = Home::new();
    let me = std::process::id() as i64;
    home.claude("ask", "busy", "", "sdk-ts", me, false, 1_799_999_000_000, "");
    let ask = r#"{"type":"assistant","isSidechain":false,"message":{"model":"m","content":[{"type":"tool_use","id":"t1","name":"mcp__ogb__ask_user","input":{}}]}}"#;
    let noise = r#"{"type":"call-started","name":"mcp__ogb__ask_user"}"#;
    home.write(".claude/projects/-x-tree/ask.jsonl", &format!("{ask}\n{noise}\n"));
    let mut reader = home.reader(None);
    assert_eq!(by_id(reader.rows(now()))["ask"].state, SessionState::needs(Reason::Question));
    // Once answered, it's back to running.
    let answer = r#"{"type":"user","isSidechain":false,"message":{"content":[{"type":"tool_result","tool_use_id":"t1"}]}}"#;
    home.write(".claude/projects/-x-tree/ask.jsonl", &format!("{ask}\n{noise}\n{answer}\n"));
    assert_eq!(by_id(reader.rows(now()))["ask"].state, SessionState::Running);
    // Claude Code's own question tool counts too.
    let own = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"AskUserQuestion"}]}}"#;
    home.write(".claude/projects/-x-tree/ask.jsonl", &format!("{ask}\n{answer}\n{own}\n"));
    assert_eq!(by_id(reader.rows(now()))["ask"].state, SessionState::needs(Reason::Question));
}
