import Foundation
import SQLite3
import Testing
@testable import WatcherCore

private let clock = Date(timeIntervalSince1970: 1_800_000_000)
private let codexID = "01a1d3f7-0e8c-7180-b30f-6da3da0e83af"

private final class Home {
    let url = FileManager.default.temporaryDirectory.appending(path: "watcher-\(UUID())")
    deinit { try? FileManager.default.removeItem(at: url) }

    func write(_ path: String, _ text: String) throws {
        let file = url.appending(path: path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(text.utf8).write(to: file)
    }

    func execute(_ path: String, _ sql: String) throws {
        try write(path + ".folder", "")
        var db: OpaquePointer?
        defer { sqlite3_close(db) }
        try #require(sqlite3_open(url.appending(path: path).path, &db) == SQLITE_OK)
        try #require(sqlite3_exec(db, sql, nil, nil, nil) == SQLITE_OK, "\(String(cString: sqlite3_errmsg(db)))")
    }

    func claude(pid: Int32 = getpid()) throws {
        try write(".claude/sessions/s.json", """
            {"pid":\(pid),"sessionId":"s","hostSessionId":"local_s","entrypoint":"claude-desktop",
            "cwd":"/x/my.app/.claude/worktrees/fix","status":"idle","statusUpdatedAt":1799999990000}
            """)
        try write("Library/Application Support/Claude/claude-code-sessions/a/local_s.json", """
            {"title":"Fix","originCwd":"/x/my.app","cwd":"/x/my.app/.claude/worktrees/fix","lastActivityAt":1799999000000}
            """)
    }

    func transcript(_ lines: [String]) throws {
        try write(".claude/projects/-x-my-app--claude-worktrees-fix/s.jsonl", lines.joined(separator: "\n") + "\n")
    }

    func codex(header: String, branch: String) throws {
        let log = url.appending(path: ".codex/log.jsonl").path
        try write(".codex/log.jsonl", """
            {"type":"session_meta","payload":{"id":"\(codexID)","source":"vscode","cwd":"/x/bookings"\(header)}}
            {"timestamp":"2026-12-15T08:20:33.361Z","type":"event_msg","payload":{"type":"task_complete"}}

            """)
        try execute(".codex/state_5.sqlite", """
            CREATE TABLE threads(id, title, cwd, rollout_path, source, archived INTEGER, git_branch);
            INSERT INTO threads VALUES('\(codexID)', 'Thread', '/x/bookings', '\(log)', 'vscode', 0, \(branch));
            """)
    }
}

private func said(_ branch: String, _ extra: String = "") -> String {
    #"{"type":"assistant","message":{"content":"hi"}\#(extra),"gitBranch":"\#(branch)"}"#
}

@Test func claudeBranchFollowsTheTranscript() async throws {
    let home = Home()
    try home.claude()
    let reader = RecentSessions(home: home.url)
    #expect(await reader.rows(now: clock).map(\.branch) == [nil])

    // The latest message wins, past long lines without a branch and text that only mentions one.
    let long = #"{"type":"file-history-snapshot","data":"\#(String(repeating: "x", count: 200_000))"}"#
    let quoted = #"{"type":"queue-operation","content":"{\"gitBranch\":\"wrong\"}"}"#
    try home.transcript([said("old"), said("fix/header"), said("helper", #","isSidechain":true"#), long, quoted])
    let row = try #require(await reader.rows(now: clock).first)
    #expect(row.branch == "fix/header")
    #expect(row.project == "my.app")
    #expect(row.source == "my.app · Claude")

    // A half-written line is ignored until it's complete.
    try home.transcript([said("fix/header"), said("feat/new"), #"{"type":"user","gitBranch":"par"#])
    #expect(await reader.rows(now: clock).first?.branch == "feat/new")
}

@Test func claudeBranchSurvivesClosure() async throws {
    let home = Home()
    try home.claude()
    try home.transcript([said("fix/header")])
    let reader = RecentSessions(home: home.url)
    #expect(await reader.rows(now: clock).first?.branch == "fix/header")
    try FileManager.default.removeItem(at: home.url.appending(path: ".claude/sessions/s.json"))
    #expect(await reader.rows(now: clock).first?.branch == "fix/header")
}

@Test(arguments: ["main", "master", "HEAD", ""])
func mainBranchAndNoBranchAreLeftOut(_ name: String) async throws {
    let home = Home()
    try home.claude()
    try home.transcript([said("fix/header"), said(name)])
    let row = try #require(await RecentSessions(home: home.url).rows(now: clock).first)
    #expect(row.branch == nil)
}

@Test func codexBranchComesFromTheCatalogOrTheLog() async throws {
    let catalog = Home()
    try catalog.codex(header: #","git":{"branch":"start"}"#, branch: "'feat/catalog'")
    #expect(await RecentSessions(home: catalog.url).rows(now: clock).map(\.branch) == ["feat/catalog"])

    let log = Home()
    try log.codex(header: #","git":{"branch":"feat/log"}"#, branch: "NULL")
    #expect(await RecentSessions(home: log.url).rows(now: clock).map(\.branch) == ["feat/log"])

    let neither = Home()
    try neither.codex(header: "", branch: "NULL")
    #expect(await RecentSessions(home: neither.url).rows(now: clock).map(\.branch) == [nil])
}

@Test func cursorBranchPrefersTheActiveOne() async throws {
    let home = Home()
    let tracked = #""trackedGitRepos":[{"repoPath":"/x","branches":[{"branchName":"feat/new","lastInteractionAt":2},{"branchName":"feat/old","lastInteractionAt":1}]}]"#
    try home.execute("Library/Application Support/Cursor/User/globalStorage/state.vscdb", """
        CREATE TABLE composerHeaders (composerId TEXT PRIMARY KEY, createdAt, lastUpdatedAt, isArchived, isSubagent, value);
        CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value);
        INSERT INTO composerHeaders VALUES
          ('active', 1799999990000, NULL, 0, 0, '{"hasPendingPlan":true,"activeBranch":{"branchName":"feat/active"},\(tracked)}'),
          ('tracked', 1799999990000, NULL, 0, 0, '{"hasPendingPlan":true,"createdOnBranch":"start",\(tracked)}'),
          ('created', 1799999990000, NULL, 0, 0, '{"hasPendingPlan":true,"createdOnBranch":"start"}'),
          ('none', 1799999990000, NULL, 0, 0, '{"hasPendingPlan":true}');
        """)
    let rows = await RecentSessions(home: home.url).rows(now: clock)
    let branches = Dictionary(uniqueKeysWithValues: rows.map { ($0.id.id, $0.branch) })
    #expect(branches == ["active": "feat/active", "tracked": "feat/new", "created": "start", "none": nil])
}
