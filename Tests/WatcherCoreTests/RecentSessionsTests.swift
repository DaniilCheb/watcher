import Foundation
import SQLite3
import Testing
@testable import WatcherCore

private let now = Date(timeIntervalSince1970: 1_800_000_000)
private let codexID = "01a1d3f7-0e8c-7180-b30f-6da3da0e83af"

private final class Home {
    let url = FileManager.default.temporaryDirectory.appending(path: "watcher-\(UUID())")
    deinit { try? FileManager.default.removeItem(at: url) }

    func write(_ path: String, _ text: String) throws {
        let file = url.appending(path: path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(text.utf8).write(to: file)
    }

    func claude(_ id: String, status: String, extra: String = "", entrypoint: String = "claude-desktop",
                pid: Int32 = getpid(), archived: Bool = false, activity: Int = 1_799_999_000_000, detail: String = "") throws {
        try write(".claude/sessions/\(id).json", """
            {"pid":\(pid),"sessionId":"\(id)","hostSessionId":"local_\(id)","entrypoint":"\(entrypoint)","cwd":"/x/tree",
            "status":"\(status)","statusUpdatedAt":1799999990000\(extra)}
            """)
        try write("Library/Application Support/Claude/claude-code-sessions/a/b/local_\(id).json", """
            {"title":"Title \(id)","originCwd":"/x/arcade","isArchived":\(archived),"lastActivityAt":\(activity),
            "turnWrapUp":{"description":"**Fixed**\\n- it"}\(detail)}
            """)
    }

    func codex(_ lines: [String], id: String = codexID) throws {
        try write(".codex/log.jsonl", lines.joined(separator: "\n") + "\n")
        var db: OpaquePointer?
        defer { sqlite3_close(db) }
        sqlite3_open(url.appending(path: ".codex/state_5.sqlite").path, &db)
        let log = url.appending(path: ".codex/log.jsonl").path
        #expect(sqlite3_exec(db, """
            CREATE TABLE threads(id, name, title, cwd, rollout_path, updated_at INTEGER, source, archived INTEGER);
            INSERT INTO threads VALUES('\(id)', NULL, 'Thread', '/x/bookings', '\(log)', 1799999000, 'vscode', 0);
            INSERT INTO threads VALUES('helper', NULL, 'Helper', '/x', '\(log)', 1799999001, '{"subagent":1}', 0);
            INSERT INTO threads VALUES('old', NULL, 'Old', '/x', '\(log)', 1799999002, 'vscode', 1);
            """, nil, nil, nil) == SQLITE_OK)
    }

    func cloud(active: String? = nil, seen: Date = .now) throws {
        try write(".codex/sqlite/placeholder", "")
        var db: OpaquePointer?
        defer { sqlite3_close(db) }
        sqlite3_open(url.appending(path: ".codex/sqlite/codex.db").path, &db)
        #expect(sqlite3_exec(db, """
            CREATE TABLE active_chat_turns(thread_id, observed_at_ms INTEGER);
            CREATE TABLE local_thread_catalog(thread_id, display_title, source_updated_at REAL, source_kind, conversation_origin, missing_candidate INTEGER);
            INSERT INTO local_thread_catalog VALUES('\(codexID)', 'Cloud work', 1799999000.5, 'chatgpt', 'tpp', 0);
            INSERT INTO local_thread_catalog VALUES('chat', 'Ordinary chat', 1799999001, 'chatgpt', NULL, 0);
            INSERT INTO local_thread_catalog VALUES('gone', 'Deleted', 1799999002, 'chatgpt', 'tpp', 1);
            INSERT INTO local_thread_catalog VALUES('local', 'Local', 1799999003, 'vscode', NULL, 0);
            """, nil, nil, nil) == SQLITE_OK)
        if let active {
            #expect(sqlite3_exec(db, "INSERT INTO active_chat_turns VALUES('\(active)', \(Int(seen.timeIntervalSince1970 * 1000)))", nil, nil, nil) == SQLITE_OK)
        }
    }

    /// Codex saves one of these when a cloud turn starts. It lasts four hours.
    func cloudTurn(started: Date, id: String = codexID) throws {
        var db: OpaquePointer?
        defer { sqlite3_close(db) }
        sqlite3_open(url.appending(path: ".codex/.codex-global-state.sqlite").path, &db)
        let expires = Int((started.timeIntervalSince1970 + 4 * 3600) * 1000)
        #expect(sqlite3_exec(db, """
            CREATE TABLE settings(scope, key, value);
            INSERT INTO settings VALUES('owner', 'chatgpt-conversation-resume-tokens-v1',
              json_object(json_array('["user","account"]', '\(id)'), json_object('expiresAtMs', \(expires), 'token', 'x')));
            """, nil, nil, nil) == SQLITE_OK)
    }

    func rows(limit: Int? = nil) async -> [Row] { await RecentSessions(home: url, finishedLimit: limit).rows(now: .now) }
}

private func marker(_ type: String, _ extra: String = "") -> String {
    #"{"timestamp":"2026-12-15T08:20:33.361Z","type":"event_msg","payload":{"type":"\#(type)"\#(extra)}}"#
}

@Test func claudeStates() async throws {
    let home = Home()
    try home.claude("busy", status: "busy")
    try home.claude("ask", status: "waiting", extra: #","waitingFor":"input needed""#)
    try home.claude("idle", status: "idle")
    try home.claude("cli", status: "busy", entrypoint: "cli")
    try home.claude("gone", status: "busy", pid: 99_999_999)
    try home.claude("archived", status: "idle", archived: true)
    try home.write(".claude/sessions/broken.json", "{")
    let rows = Dictionary(uniqueKeysWithValues: await home.rows().map { ($0.id.id, $0) })
    #expect(Set(rows.keys) == ["busy", "ask", "idle"])
    #expect(rows["busy"]?.state == .running)
    #expect(rows["ask"]?.state == .needsYou(.question))
    #expect(rows["idle"]?.state == .ready(stoppedEarly: false))
    #expect(rows["idle"]?.detail == "Fixed it")
    #expect(rows["idle"]?.title == "Title idle")
    #expect(rows["idle"]?.project == "arcade")
    #expect(rows["idle"]?.since == Date(timeIntervalSince1970: 1_799_999_000))
    #expect(rows["idle"]?.link?.absoluteString == "claude://claude.ai/epitaxy/local_idle")
}

/// Claude saves a turn that ends with a question as idle, and notes the question separately.
@Test func claudeTurnEndingWithAQuestionNeedsYou() async throws {
    func saved(_ summary: String, for message: String = "m1") -> String {
        #","lastAssistantUuid":"m1","postTurnSummaryFor":"\#(message)","postTurnSummary":{\#(summary)}"#
    }
    let home = Home()
    try home.claude("asks", status: "idle", detail: saved(#""asks_user":true"#))
    try home.claude("busy", status: "busy", detail: saved(#""asks_user":true"#))
    try home.claude("older", status: "idle", detail: saved(#""asks_user":true"#, for: "m0"))
    try home.claude("blocked", status: "idle", detail: saved(#""status_category":"blocked","needs_action":"which one.""#))
    let rows = Dictionary(uniqueKeysWithValues: await home.rows(limit: 4).map { ($0.id.id, $0) })
    #expect(rows["asks"]?.detail == "Waiting for your answer")
    #expect(rows["asks"]?.canBeDone == true)
    #expect(rows["asks"]?.since == Date(timeIntervalSince1970: 1_799_999_000))
    #expect(rows["busy"]?.state == .running)
    #expect(rows["older"]?.state == .ready(stoppedEarly: false))
    #expect(rows["blocked"]?.state == .ready(stoppedEarly: false))
}

/// Claude saves a turn cut short by a usage limit as idle, with the error and its reset time.
@Test func claudeUsageLimitNeedsYou() async throws {
    func stopped(resets: Int?, lastMessage: String = "m2") -> String {
        let limit = resets.map { #","priorErrorMark":{"planLimit":{"limit":"five_hour","resetsAt":\#($0)}}"# } ?? ""
        return #","error":"You've hit your 5-hour limit","errorRows":{"uuids":["m1","m2"]},"lastAssistantUuid":"\#(lastMessage)""# + limit
    }
    let home = Home()
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    try home.claude("waiting", status: "idle", detail: stopped(resets: 1_800_003_600_000))
    try home.claude("reset", status: "idle", detail: stopped(resets: 1_799_996_400_000))
    try home.claude("resumed", status: "idle", detail: stopped(resets: 1_800_003_600_000, lastMessage: "m3"))
    try home.claude("busy", status: "busy", detail: stopped(resets: 1_800_003_600_000))
    try home.claude("failed", status: "idle", detail: stopped(resets: nil))
    let rows = Dictionary(uniqueKeysWithValues: await RecentSessions(home: home.url).rows(now: now).map { ($0.id.id, $0) })
    #expect(rows["waiting"]?.state == .needsYou(.limit(resets: Date(timeIntervalSince1970: 1_800_003_600))))
    #expect(rows["waiting"]?.canBeDone == true)
    #expect(rows["reset"]?.state == .needsYou(.limit(resets: nil)))
    #expect(rows["reset"]?.detail == "Stopped at the usage limit")
    #expect(rows["resumed"]?.state == .ready(stoppedEarly: false))
    #expect(rows["busy"]?.state == .running)
    #expect(rows["failed"]?.state == .needsYou(.error))
}

private func questionDetail(lastMessage: String = "m1", summaryFor: String = "m1") -> String {
    #","lastAssistantUuid":"\#(lastMessage)","postTurnSummaryFor":"\#(summaryFor)","postTurnSummary":{"asks_user":true}"#
}

@Test func claudeQuestionSurvivesClosureAndRestart() async throws {
    let home = Home()
    let file = home.url.appending(path: "Watcher/reviews.json")
    try home.claude("question", status: "idle", detail: questionDetail())
    let reader = RecentSessions(home: home.url, reviewFile: file)
    let before = await reader.rows()
    #expect(before.first?.state == .needsYou(.reply))
    try FileManager.default.removeItem(at: home.url.appending(path: ".claude/sessions/question.json"))
    let after = await reader.rows()
    #expect(after.first?.state == .needsYou(.reply))
    let restarted = await RecentSessions(home: home.url, reviewFile: file).rows()
    #expect(restarted.first?.state == .needsYou(.reply))
}

@Test func claudeQuestionRequiresMatchingMessageIDs() async throws {
    let home = Home()
    try home.claude("missing", status: "idle", detail: #","postTurnSummary":{"asks_user":true}"#)
    try home.claude("empty", status: "idle", detail: questionDetail(lastMessage: "", summaryFor: ""))
    try home.claude("blank", status: "idle", detail: questionDetail(lastMessage: " ", summaryFor: " "))
    try home.claude("different", status: "idle", detail: questionDetail(lastMessage: "m2"))
    let rows = await home.rows()
    #expect(rows.count == 4)
    for row in rows { #expect(row.state == .ready(stoppedEarly: false), "Session \(row.id.id)") }
}

@MainActor @Test func onlyFinishedClaudeQuestionsCanBeDismissed() async throws {
    let home = Home()
    try home.claude("ask", status: "waiting", extra: #","waitingFor":"input needed""#, detail: questionDetail())
    try home.claude("permission", status: "waiting", extra: #","waitingFor":"tool approval""#, detail: questionDetail())
    try home.claude("finished", status: "idle", detail: questionDetail())
    try home.claude("running", status: "busy", detail: questionDetail())
    let reader = RecentSessions(home: home.url)
    let marks = home.url.appending(path: "Watcher/done.json")
    let list = SessionList(rows: await reader.rows(), doneFile: marks)
    #expect(list.spokenSummary == "3 needs you, 1 running")
    #expect(list.model.needsYou.last?.id.id == "finished")
    for row in list.model.needsYou where row.id.id != "finished" {
        #expect(!row.canBeDone)
        list.markDone(row)
    }
    #expect(list.model.needsYou.count == 3)
    let reply = try #require(list.model.needsYou.last)
    list.markDone(reply)
    #expect(list.spokenSummary == "2 needs you, 1 running")
    list.undoDone()
    #expect(list.model.needsYou.last == reply)
    list.markDone(reply)
    let reopened = SessionList(rows: await reader.rows(), doneFile: marks)
    #expect(reopened.model.needsYou.count == 2)
    try home.claude("finished", status: "busy", detail: questionDetail())
    reopened.update(await reader.rows())
    #expect(reopened.spokenSummary == "2 needs you, 2 running")
}

@Test func claudeLateSummaryAppliesOnlyToTheCurrentMessage() async throws {
    let home = Home()
    let reader = RecentSessions(home: home.url)
    // Use distinct modification times so cache invalidation doesn't depend on clock resolution.
    func writeTurn(_ detail: String, at offset: TimeInterval) throws {
        try home.claude("thread", status: "idle", detail: detail)
        let file = home.url.appending(path: "Library/Application Support/Claude/claude-code-sessions/a/b/local_thread.json")
        try FileManager.default.setAttributes([.modificationDate: now.addingTimeInterval(offset)], ofItemAtPath: file.path)
    }
    try writeTurn("", at: 0)
    let initial = await reader.rows()
    #expect(initial.first?.state == .ready(stoppedEarly: false))
    try writeTurn(questionDetail(), at: 1)
    let updated = await reader.rows()
    #expect(updated.first?.state == .needsYou(.reply))
    #expect(initial.first?.since == updated.first?.since)
    try writeTurn(questionDetail(lastMessage: "m2"), at: 2)
    let next = await reader.rows()
    #expect(next.first?.state == .ready(stoppedEarly: false))
}

@Test func keepsOnlyTheLatestFinished() async throws {
    let home = Home()
    for n in 1...5 { try home.claude("s\(n)", status: "idle", activity: 1_799_999_000_000 + n) }
    try home.claude("busy", status: "busy")
    #expect(Set(await home.rows(limit: 2).map(\.id.id)) == ["busy", "s4", "s5"])
}

@Test func codexFinished() async throws {
    let home = Home()
    try home.codex([marker("task_started"), marker("task_complete", #","last_agent_message":"All done""#),
                    #"{"type":"other","payload":{"text":"\"payload\":{\"type\":\"task_started\""}}"#])
    let rows = await home.rows()
    #expect(rows.map(\.title) == ["Thread"])
    #expect(rows.first?.state == .ready(stoppedEarly: false))
    #expect(rows.first?.detail == "All done")
    #expect(rows.first?.link?.absoluteString == "codex://threads/\(codexID)")
}

@Test func codexRunningAndStopped() async throws {
    let running = Home()
    try running.codex([marker("task_complete"), marker("task_started")])
    #expect(await running.rows().first?.state == .running)
    let stopped = Home()
    try stopped.codex([marker("task_started"), marker("turn_aborted")])
    #expect(await stopped.rows().first?.state == .ready(stoppedEarly: true))
}

@Test func importedCodexThreadsAreHidden() async throws {
    let home = Home()
    try home.codex([marker("task_complete")])
    try home.write(".codex/external_agent_session_imports.json", #"{"records":[{"imported_thread_id":"\#(codexID)"}]}"#)
    #expect(await home.rows().isEmpty)
}

@Test func codexCloudChats() async throws {
    let finished = Home()
    try finished.cloud()
    let rows = await finished.rows()
    #expect(rows.map(\.title) == ["Cloud work"])
    #expect(rows.first?.state == .ready(stoppedEarly: false))
    #expect(rows.first?.source == "No repo · Codex")
    #expect(rows.first?.since == Date(timeIntervalSince1970: 1_799_999_000.5))
    #expect(rows.first?.link?.absoluteString == "https://chatgpt.com/c/\(codexID)")
    let running = Home()
    try running.cloud(active: codexID)
    #expect(await running.rows().first?.state == .running)
    let leftover = Home()
    try leftover.cloud(active: codexID, seen: .now - 3 * 3600)
    #expect(await leftover.rows().first?.state == .ready(stoppedEarly: false))
    #expect(codexCloudLink("../x") == nil)
}

@Test func codexCloudTurnIsRunningUntilItsChatIsSaved() async throws {
    let saved = Date(timeIntervalSince1970: 1_799_999_000.5)
    func rows(started: Date, now: Date, limit: Int = 4) async throws -> [Row] {
        let home = Home()
        try home.cloud()
        try home.cloudTurn(started: started)
        return await RecentSessions(home: home.url, finishedLimit: limit).rows(now: now)
    }
    let start = saved + 60
    let running = try await rows(started: start, now: start + 30)
    #expect(running.map(\.state) == [.running])
    #expect(abs((running.first?.since ?? .distantPast).timeIntervalSince(start)) < 0.01)
    // A chat not used for a while still shows when it starts again.
    #expect(try await rows(started: start, now: start + 30, limit: 0).map(\.state) == [.running])
    #expect(try await rows(started: saved - 60, now: start).map(\.state) == [.ready(stoppedEarly: false)])
    #expect(try await rows(started: start, now: start + 5 * 3600).map(\.state) == [.ready(stoppedEarly: false)])
}

@Test func newCodexCloudChatShowsBeforeCodexListsIt() async throws {
    let newID = "6b2187ab-9308-83ed-ae7f-3ee1a9e5a092"
    let start = Date(timeIntervalSince1970: 1_799_999_100)
    func running(_ id: String) async throws -> [Row] {
        let home = Home()
        try home.cloud()
        try home.cloudTurn(started: start, id: id)
        return await RecentSessions(home: home.url).rows(now: start + 30).filter { $0.state == .running }
    }
    let new = try await running(newID)
    #expect(new.map(\.title) == ["New Codex chat"])
    #expect(new.first?.link?.absoluteString == "https://chatgpt.com/c/\(newID)")
    #expect(try await running("chat").isEmpty)
    #expect(try await running("gone").isEmpty)
}

@Test func missingFilesGiveNoRows() async {
    #expect(await Home().rows().isEmpty)
}

@Test func badIDsHaveNoLink() {
    #expect(sessionLink(for: SessionKey(app: .claude, id: "a"), hostSessionID: nil) == nil)
    #expect(sessionLink(for: SessionKey(app: .claude, id: "a"), hostSessionID: "local_a/../new") == nil)
    #expect(sessionLink(for: SessionKey(app: .codex, id: "../x"), hostSessionID: nil) == nil)
}

@Test func oneLineIsClean() {
    #expect(oneLine("**Done**\n\n- fixed `x` 👩‍👩‍👧", limit: 200) == "Done fixed x 👩‍👩‍👧")
    let cut = oneLine(String(repeating: "😀", count: 300), limit: 200)
    #expect(cut.count == 200 && cut.hasSuffix("…"))
}

@Test func runningSessionSurvivesTwelveNewerReviews() async throws {
    let home = Home()
    try home.codex([marker("task_started")])
    try home.write(".codex/done.jsonl", marker("task_complete") + "\n")
    var db: OpaquePointer?
    sqlite3_open(home.url.appending(path: ".codex/state_5.sqlite").path, &db)
    defer { sqlite3_close(db) }
    for i in 1...12 {
        let path = home.url.appending(path: ".codex/done.jsonl").path
        #expect(sqlite3_exec(db, "INSERT INTO threads VALUES('done\(i)', NULL, 'Newer \(i)', '/work', '\(path)', 1800000000, 'vscode', 0)", nil, nil, nil) == SQLITE_OK)
    }
    let snapshot = await RecentSessions(home: home.url).snapshot()
    #expect(snapshot.warnings.isEmpty)
    #expect(snapshot.rows.count == 13)
    #expect(snapshot.rows.contains { $0.id.id == codexID && $0.state == .running })
    #expect(await home.rows(limit: 0).map(\.state) == [.running])
}

@Test func newestCompatibleStateVersionWinsAndReportsFallback() async throws {
    let home = Home()
    try home.codex([marker("task_started")])
    let reader = RecentSessions(home: home.url)
    try FileManager.default.moveItem(at: home.url.appending(path: ".codex/state_5.sqlite"),
                                     to: home.url.appending(path: ".codex/state_10.sqlite"))
    try home.write(".codex/state_9.sqlite", "obsolete")
    #expect(await reader.snapshot().warnings.isEmpty)
    #expect(await reader.rows().first?.state == .running)
    try home.write(".codex/state_11.sqlite", "invalid database")
    let fallback = await reader.snapshot()
    #expect(fallback.warnings == [.codex])
    #expect(fallback.rows.first?.state == .running)
}

@Test func changedFieldOrderAndWhitespaceAndPartialWrites() async throws {
    let home = Home()
    try home.codex([marker("task_started"),
        #"{"payload": { "last_agent_message":"Done", "type" : "task_complete" }, "timestamp":"2026-12-15T08:20:33Z", "type":"event_msg"}"#,
        #"{"payload":{"type":"task_started"},"type":"response_item"}"#,
        #"{"payload":{"type":"task_started""#])
    let rows = await home.rows()
    #expect(rows.first?.state == .ready(stoppedEarly: false))
    #expect(rows.first?.detail == "Done")
}

@Test func longRunningTurnAndChangedLog() async throws {
    let home = Home()
    let record = #"{"type":"other","payload":{"text":"\#(String(repeating: "a", count: 65536))"}}"#
    try home.codex([marker("task_started")] + Array(repeating: record, count: 257))
    let reader = RecentSessions(home: home.url)
    #expect(await reader.rows().first?.state == .running)
    #expect(await reader.rows().first?.state == .running)
    try home.write(".codex/log.jsonl", marker("task_complete", #","last_agent_message":"\#(String(repeating: "b", count: 150000))""#))
    #expect(await reader.rows().first?.detail?.count == 200)
    try home.write(".codex/log.jsonl", "unreadable")
    #expect(await reader.snapshot().warnings == [.codexLog])
    try home.write(".codex/log.jsonl", marker("turn_aborted"))
    #expect(await reader.snapshot().warnings.isEmpty)
    #expect(await reader.rows().first?.state == .ready(stoppedEarly: true))
}

@MainActor @Test func fifthReviewSurvivesDoneAndRefresh() async throws {
    let home = Home()
    for n in 1...5 { try home.claude("s\(n)", status: "idle", activity: 1_799_999_000_000 + n) }
    let reader = RecentSessions(home: home.url)
    let list = SessionList()
    list.update(await reader.snapshot())
    #expect(list.model.ready.count == 5)
    for row in list.model.ready.prefix(4) { list.markDone(row) }
    list.update(await reader.snapshot())
    #expect(list.model.ready.map(\.id.id) == ["s1"])
}

@MainActor @Test func warningsAreVisibleAndRecover() async throws {
    let home = Home()
    let reader = RecentSessions(home: home.url)
    let list = SessionList()
    list.update(await reader.snapshot())
    #expect(list.notices == [.missing])
    try home.write(".claude/sessions/current.json", "{")
    try home.write(".codex/state_5.sqlite", "not a database")
    list.update(await reader.snapshot())
    #expect(list.notices == [.claude, .codex])
    #expect(!list.spokenSummary.contains("Nothing needs you"))
    try FileManager.default.removeItem(at: home.url.appending(path: ".codex/state_5.sqlite"))
    try home.claude("current", status: "busy")
    list.update(await reader.snapshot())
    #expect(list.notices.isEmpty)
    #expect(list.spokenSummary == "1 running")
    try home.claude("current", status: "unexpected")
    list.update(await reader.snapshot())
    #expect(list.notices == [.unknown])
    #expect(!list.spokenSummary.contains("Nothing needs you"))
}

@MainActor @Test func closedClaudeReviewSurvivesRestartUntilDoneOrArchived() async throws {
    let home = Home()
    let file = home.url.appending(path: "Watcher/reviews.json")
    let marks = home.url.appending(path: "Watcher/done.json")
    try home.claude("closed", status: "idle")
    let initial = await RecentSessions(home: home.url, reviewFile: file).rows()
    #expect(initial.count == 1)
    let stored = try String(contentsOf: file, encoding: .utf8)
    #expect(!stored.contains("Title") && !stored.contains("Fixed") && !stored.contains("arcade"))
    try FileManager.default.removeItem(at: home.url.appending(path: ".claude/sessions/closed.json"))
    let reader = RecentSessions(home: home.url, reviewFile: file)
    let restored = await reader.rows()
    #expect(restored == initial)
    let list = SessionList(rows: restored, doneFile: marks)
    list.markDone(try #require(restored.first))
    let next = SessionList(rows: await reader.rows(), doneFile: marks)
    #expect(next.model.isEmpty)
    next.showDoneAgain()
    #expect(next.model.ready == initial)
    try home.claude("closed", status: "idle", archived: true)
    #expect(await reader.rows().isEmpty)
}

@Test func incompatibleCloudCatalogAndMissingLocalLogWarn() async throws {
    let home = Home()
    try home.codex([marker("task_started")])
    try home.write(".codex/sqlite/codex.db", "broken")
    try FileManager.default.removeItem(at: home.url.appending(path: ".codex/log.jsonl"))
    let snapshot = await RecentSessions(home: home.url).snapshot()
    #expect(snapshot.warnings == [.codexLog, .cloud])
}

@Test func olderSchemaWithoutOptionalTitlesStillWorks() async throws {
    let home = Home()
    try home.codex([marker("task_started")])
    var db: OpaquePointer?
    sqlite3_open(home.url.appending(path: ".codex/state_5.sqlite").path, &db)
    defer { sqlite3_close(db) }
    #expect(sqlite3_exec(db, "ALTER TABLE threads DROP COLUMN name", nil, nil, nil) == SQLITE_OK)
    let snapshot = await RecentSessions(home: home.url).snapshot()
    #expect(snapshot.warnings.isEmpty)
    #expect(snapshot.rows.map(\.title) == ["Thread"])
}

// MARK: Usage

private func usageEvent(_ percent: Double, resets: Int = 1_900_000_000, reached: String = "null",
                        at stamp: String = "2026-12-15T08:20:33.361Z") -> String {
    #"{"timestamp":"\#(stamp)","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":\#(percent),"window_minutes":10080,"resets_at":\#(resets)},"secondary":null,"rate_limit_reached_type":\#(reached)}}}"#
}

private let usageNull = #"{"timestamp":"2026-12-15T08:20:34.000Z","type":"event_msg","payload":{"type":"token_count","rate_limits":null}}"#

private func limitStop(resets: Date) -> String {
    #","error":"You've hit your 5-hour limit","errorRows":{"uuids":["m1"]},"lastAssistantUuid":"m1","priorErrorMark":{"planLimit":{"limit":"five_hour","resetsAt":\#(Int(resets.timeIntervalSince1970 * 1000))}}"#
}

@Test func codexUsageFromTheLatestEvent() async throws {
    let home = Home()
    try home.codex([marker("task_started"), usageEvent(10), usageEvent(22.4), usageNull, marker("task_complete")])
    let usage = await RecentSessions(home: home.url).snapshot(now: Date(timeIntervalSince1970: 1_800_000_000)).usage
    #expect(usage.codex?.percent == 22)
    #expect(usage.codex?.primary.name == "Weekly")
    #expect(usage.codex?.primary.resetsAt == Date(timeIntervalSince1970: 1_900_000_000))
    #expect(usage.codex?.isFull == false)
    #expect(abs((usage.codex?.recordedAt.timeIntervalSince1970 ?? 0) - 1_797_322_833.361) < 0.001)
    #expect(usage.claude == nil)
}

@Test func codexUsageWhileATurnRuns() async throws {
    let home = Home()
    try home.codex([marker("task_started"), usageEvent(100, reached: #""primary""#)])
    let usage = await RecentSessions(home: home.url).snapshot(now: Date(timeIntervalSince1970: 1_800_000_000)).usage
    #expect(usage.codex?.isFull == true)
}

@Test func codexUsageAfterItsReset() async throws {
    let home = Home()
    try home.codex([marker("task_started"), usageEvent(80, resets: 1_700_000_000, reached: #""primary""#), marker("task_complete")])
    let usage = await RecentSessions(home: home.url).snapshot(now: Date(timeIntervalSince1970: 1_800_000_000)).usage
    #expect(usage.codex?.percent == 0)
    #expect(usage.codex?.isFull == false)
    #expect(usage.codex?.detail == "Weekly left · reset")
}

@Test func codexUsageNewestRecordedWins() async throws {
    let home = Home()
    try home.codex([marker("task_started"), usageEvent(40, at: "2026-12-15T09:00:00Z"), marker("task_complete")])
    // A second thread whose log is newer on disk but recorded its usage earlier.
    try home.write(".codex/other.jsonl", [marker("task_started"), usageEvent(5, at: "2026-12-14T09:00:00Z"),
                                          marker("task_complete")].joined(separator: "\n") + "\n")
    var db: OpaquePointer?
    sqlite3_open(home.url.appending(path: ".codex/state_5.sqlite").path, &db)
    #expect(sqlite3_exec(db, "INSERT INTO threads VALUES('second', NULL, 'Second', '/x', '\(home.url.appending(path: ".codex/other.jsonl").path)', 1799999009, 'vscode', 0)", nil, nil, nil) == SQLITE_OK)
    sqlite3_close(db)
    let usage = await RecentSessions(home: home.url).snapshot(now: Date(timeIntervalSince1970: 1_800_000_000)).usage
    #expect(usage.codex?.percent == 40)
}

@Test func claudeLimitStatus() async throws {
    let home = Home()
    let now = Date.now
    #expect(await RecentSessions(home: home.url).snapshot(now: now).usage.claude == nil)
    try home.claude("fine", status: "idle")
    #expect(await RecentSessions(home: home.url).snapshot(now: now).usage.claude == ClaudeUsage(limitedUntil: nil))

    let soon = Date(timeIntervalSince1970: (now.timeIntervalSince1970 + 3600).rounded())
    try home.claude("limited", status: "idle", detail: limitStop(resets: soon))
    try home.claude("passed", status: "idle", detail: limitStop(resets: now.addingTimeInterval(-60)))
    #expect(await RecentSessions(home: home.url).snapshot(now: now).usage.claude == ClaudeUsage(limitedUntil: soon))

    // A file untouched for over a week can't hold a limit that is still running.
    let file = home.url.appending(path: "Library/Application Support/Claude/claude-code-sessions/a/b/local_limited.json")
    try FileManager.default.setAttributes([.modificationDate: now.addingTimeInterval(-8 * 86400)], ofItemAtPath: file.path)
    #expect(await RecentSessions(home: home.url).snapshot(now: now).usage.claude == ClaudeUsage(limitedUntil: nil))
}

@Test func claudeUsageFromTheModFile() async throws {
    let home = Home()
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    try home.claude("fine", status: "idle")
    try home.write("Library/Application Support/Watcher/claude-usage.json", """
    {"version":1,"recordedAt":"2027-01-15T07:50:00.000Z","windows":[
     {"kind":"five_hour","percentUsed":11,"resetsAt":"2027-01-15T09:30:00.000Z"},
     {"kind":"seven_day","percentUsed":70.5,"resetsAt":"2027-01-16T19:00:00Z"},
     {"kind":"spend_limit","percentUsed":3,"resetsAt":null}]}
    """)
    let claude = try #require(await RecentSessions(home: home.url).snapshot(now: now).usage.claude)
    #expect(claude.fiveHour == UsageWindow(usedPercent: 11, minutes: 300, resetsAt: Date(timeIntervalSince1970: 1_800_005_400)))
    #expect(claude.weekly == UsageWindow(usedPercent: 70.5, minutes: 10080, resetsAt: Date(timeIntervalSince1970: 1_800_126_000)))
    #expect(claude.limitedUntil == nil)
}

@Test func claudeUsageIgnoresABrokenModFile() async throws {
    let home = Home()
    try home.claude("fine", status: "idle")
    try home.write("Library/Application Support/Watcher/claude-usage.json", "{\"windows\": [")
    #expect(await RecentSessions(home: home.url).snapshot().usage.claude == ClaudeUsage(limitedUntil: nil))
}

@MainActor @Test func codexUsesRecentDesktopLogsUntilCatalogRecovers() async throws {
    let home = Home()
    let reader = RecentSessions(home: home.url)
    let directory = ".codex/sessions/2026/12/15"
    func rollout(_ id: String, source: String = "vscode", folder: String = "project") throws -> String {
        let path = "\(directory)/rollout-2026-12-15T08-20-33-\(id).jsonl"
        let meta = #"{"type":"session_meta","payload":{"id":"\#(id)","source":"\#(source)","cwd":"/work/\#(folder)"}}"#
        try home.write(path, [meta, marker("task_started"), usageEvent(35), ""].joined(separator: "\n"))
        return path
    }
    _ = try rollout(codexID)
    _ = try rollout(UUID().uuidString, source: "cli")
    _ = try rollout(UUID().uuidString, source: "subagent")
    let imported = UUID().uuidString
    _ = try rollout(imported)
    try home.write(".codex/external_agent_session_imports.json", #"{"imported_thread_id":"\#(imported)"}"#)
    let old = try rollout(UUID().uuidString)
    try FileManager.default.setAttributes([.modificationDate: Date.now - 8 * 86400],
                                          ofItemAtPath: home.url.appending(path: old).path)
    try home.write(".codex/state_6.sqlite", "invalid")
    let fallback = await reader.snapshot()
    #expect(fallback.rows.map(\.id.id) == [codexID])
    #expect(fallback.rows.first?.state == .running)
    #expect(fallback.rows.first?.project == "project")
    #expect(fallback.usage.codex?.percent == 35)
    #expect(fallback.warnings == [.codexFallback])
    let list = SessionList()
    list.update(fallback)
    #expect(!list.hasWarning)
    #expect(list.spokenSummary.contains(SessionWarning.codexFallback.message))
    list.update(SessionSnapshot(rows: fallback.rows, warnings: [.codexFallback, .cursor]))
    #expect(list.hasWarning)

    try home.codex([marker("task_complete")])
    let older = await reader.snapshot()
    #expect(older.rows.map(\.state) == [.running])
    #expect(older.rows.first?.title == "Thread")
    try FileManager.default.removeItem(at: home.url.appending(path: ".codex/state_6.sqlite"))
    let repaired = await reader.snapshot()
    #expect(repaired.warnings.isEmpty)
    #expect(repaired.rows.map(\.state) == [.ready(stoppedEarly: false)])
}

@Test func codexFallbackVerifiesIdentityAndDefersToAHealthyEmptyIndex() async throws {
    let home = Home()
    let reader = RecentSessions(home: home.url)
    let file = "rollout-2026-12-15T08-20-33-\(codexID).jsonl"
    let path = ".codex/sessions/2026/12/15/\(file)"
    let log = #"{"type":"session_meta","payload":{"id":"\#(codexID)","source":"vscode"}}"# + "\n" + marker("task_started") + "\n"
    try home.write(".codex/archived_sessions/\(file)", log)
    try home.write(".codex/sessions/rollout-\(UUID().uuidString).jsonl", log)
    try home.write(path, marker("task_started") + "\n")
    let unverified = await reader.snapshot()
    #expect(unverified.rows.isEmpty)
    #expect(unverified.warnings == [.codex])
    try home.write(path, log)
    #expect(await reader.rows().map(\.state) == [.running])
    try home.write(path, log + marker("task_complete") + "\n")
    #expect(await reader.rows().map(\.state) == [.ready(stoppedEarly: false)])
    try home.codex([marker("task_started")])
    var db: OpaquePointer?
    defer { sqlite3_close(db) }
    try #require(sqlite3_open(home.url.appending(path: ".codex/state_5.sqlite").path, &db) == SQLITE_OK)
    try #require(sqlite3_exec(db, "UPDATE threads SET archived = 1", nil, nil, nil) == SQLITE_OK)
    let archived = await reader.snapshot()
    #expect(archived.rows.isEmpty)
    #expect(archived.warnings.isEmpty)
}

@Test func codexCloudToleratesMissingTitleAndAvoidsFalseCompletion() async throws {
    let home = Home()
    try home.cloud()
    let reader = RecentSessions(home: home.url)
    var db: OpaquePointer?
    defer { sqlite3_close(db) }
    try #require(sqlite3_open(home.url.appending(path: ".codex/sqlite/codex.db").path, &db) == SQLITE_OK)
    try #require(sqlite3_exec(db, "ALTER TABLE local_thread_catalog DROP COLUMN display_title", nil, nil, nil) == SQLITE_OK)
    let untitled = await reader.snapshot()
    #expect(untitled.rows.map(\.title) == ["Untitled session"])
    #expect(untitled.warnings.isEmpty)
    try #require(sqlite3_exec(db, "DROP TABLE active_chat_turns", nil, nil, nil) == SQLITE_OK)
    let uncertain = await reader.snapshot()
    #expect(uncertain.rows.map(\.state) == [.unknown])
    #expect(uncertain.warnings.contains(.cloud))
    try home.cloudTurn(started: now - 60)
    #expect(await reader.rows(now: now).map(\.state) == [.running])
    try #require(sqlite3_exec(db, "CREATE TABLE active_chat_turns(thread_id, observed_at_ms INTEGER)", nil, nil, nil) == SQLITE_OK)
    let repaired = await reader.snapshot(now: now)
    #expect(repaired.warnings.isEmpty)
    try FileManager.default.removeItem(at: home.url.appending(path: ".codex/.codex-global-state.sqlite"))
    #expect(await reader.rows(now: now).map(\.state) == [.unknown])
}
