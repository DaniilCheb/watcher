import Foundation
import SQLite3
import Testing
@testable import WatcherCore

private let cursorDB = "Library/Application Support/Cursor/User/globalStorage/state.vscdb"
private let googleDB = ".gemini/antigravity/conversation_summaries.db"
private let clock = Date(timeIntervalSince1970: 1_800_000_000)

private final class Catalogs {
    let home = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    deinit { try? FileManager.default.removeItem(at: home) }

    func execute(_ path: String, _ sql: String) throws {
        let file = home.appending(path: path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        var db: OpaquePointer?
        defer { sqlite3_close(db) }
        try #require(sqlite3_open(file.path, &db) == SQLITE_OK)
        try #require(sqlite3_exec(db, sql, nil, nil, nil) == SQLITE_OK, "\(String(cString: sqlite3_errmsg(db)))")
    }

    func cursor() throws {
        try execute(cursorDB, """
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
              ('composerData:done','{"status":"completed"}');
            """)
    }

    func google() throws {
        try execute(googleDB, """
            CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title, last_modified_time,
                workspace_uris, status, parent_conversation_id, nesting_depth, killed, not_fully_idle);
            INSERT INTO conversation_summaries VALUES
              ('same','Test', '2027-01-15 07:59:55.123456789+00:00','["file:///tmp/Pixel%20Farm"]','CASCADE_RUN_STATUS_IDLE','',0,0,0),
              ('waiting','Approve',1799999999000,NULL,'CASCADE_RUN_STATUS_WAITING_FOR_USER','',0,0,0),
              ('run','Work',1799999999,NULL,'CASCADE_RUN_STATUS_RUNNING','',0,0,0),
              ('stop','Stop',1799999999,NULL,'CASCADE_RUN_STATUS_IDLE','',0,1,0),
              ('child','Child',1799999999,NULL,'CASCADE_RUN_STATUS_RUNNING','same',1,0,0),
              ('old','Old',1700000000,NULL,'CASCADE_RUN_STATUS_IDLE',NULL,0,0,0);
            """)
    }
}

@Test func cursorReportsAgentStatesAndFiltersHistory() async throws {
    let db = Catalogs()
    try db.cursor()
    let reader = RecentSessions(home: db.home)
    let snapshot = await reader.snapshot(now: clock)
    #expect(snapshot.warnings.isEmpty)
    let rows = Dictionary(uniqueKeysWithValues: snapshot.rows.map { ($0.id.id, $0) })
    #expect(rows.count == 4)
    #expect(rows["same"]?.state == .running)
    #expect(rows["same"]?.source == "Farm · Cursor")
    #expect(rows["same"]?.link == nil)
    #expect(rows["blocked"]?.state == .needsYou(.decision))
    #expect(rows["blocked"]?.canBeDone == false)
    #expect(rows["plan"]?.state == .needsYou(.plan))
    #expect(rows["done"]?.state == .ready(stoppedEarly: false))
    #expect(rows["done"]?.link?.absoluteString == "cursor://anysphere.cursor-deeplink/background-agent?bcId=bc-11111111-2222-3333-4444-555555555555")
    #expect(sessionLink(for: SessionKey(app: .cursor, id: "local"), hostSessionID: "bc-bad&extra=1") == nil)
    try db.execute(cursorDB, "UPDATE cursorDiskKV SET value = '{\"status\":\"aborted\"}' WHERE key='composerData:same'")
    let refreshed = await reader.rows(now: clock)
    #expect(refreshed.first { $0.id.id == "same" }?.state == .ready(stoppedEarly: true))
}

@Test func antigravityReadsSummaryMetadata() async throws {
    let db = Catalogs()
    try db.google()
    let snapshot = await RecentSessions(home: db.home).snapshot(now: clock)
    #expect(snapshot.warnings.isEmpty)
    let rows = Dictionary(uniqueKeysWithValues: snapshot.rows.map { ($0.id.id, $0) })
    #expect(rows.count == 4)
    let finished = try #require(rows["same"])
    #expect(finished.state == .ready(stoppedEarly: false))
    #expect(finished.source == "Pixel Farm · Antigravity")
    #expect(abs(finished.since.timeIntervalSince(clock) + 4.877) < 0.001)
    #expect(rows["waiting"]?.state == .needsYou(.decision))
    #expect(rows["run"]?.state == .running)
    #expect(rows["stop"]?.state == .ready(stoppedEarly: true))
}

@MainActor @Test func sameIDInTwoAppsDoesNotShareDone() async throws {
    let db = Catalogs()
    try db.cursor()
    try db.google()
    let reader = RecentSessions(home: db.home)
    let rows = await reader.rows(now: clock)
    let list = SessionList(rows: rows)
    #expect(list.model.runningCount == 2)
    let finished = try #require(list.model.ready.first { $0.id.id == "same" })
    list.markDone(finished)
    #expect(list.model.running.contains { $0.id == SessionKey(app: .cursor, id: "same") })
    #expect(!list.model.ready.contains(finished))
    list.undoDone()
    #expect(list.model.ready.contains(finished))
    let stale = await reader.snapshot(now: clock + 3600)
    #expect(stale.warnings == [.unknown])
    #expect(ListModel(rows: stale.rows).runningCount == 0)
}

@Test func catalogFailuresStayIsolatedAndRecover() async throws {
    let db = Catalogs()
    try db.cursor()
    try db.execute(googleDB, "CREATE TABLE unrelated (id)")
    let reader = RecentSessions(home: db.home)
    let partial = await reader.snapshot(now: clock)
    #expect(partial.warnings == [.antigravity])
    #expect(partial.rows.count == 4)
    try db.google()
    let repaired = await reader.snapshot(now: clock)
    #expect(repaired.warnings.isEmpty)
    try FileManager.default.removeItem(at: db.home.appending(path: cursorDB))
    let missing = await reader.snapshot(now: clock)
    #expect(missing.warnings == [.cursor])
    #expect(missing.rows.count == 4)
}

@Test func cursorRecoversMissingColumnsFromHeaderJSON() async throws {
    let db = Catalogs()
    try db.execute(cursorDB, """
        CREATE TABLE composerHeaders (value TEXT);
        CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value);
        INSERT INTO composerHeaders VALUES
          ('{"composerId":"agent","createdAt":1799999990000,"isArchived":false,"isSubagent":false}'),
          ('{"composerId":"plan","lastUpdatedAt":1799999990000,"isArchived":0,"isSubagent":0,"hasPendingPlan":true}'),
          ('{"composerId":"child","createdAt":1799999990000,"isArchived":0,"isSubagent":1,"hasPendingPlan":true}'),
          ('{"composerId":"hidden","createdAt":1799999990000,"isArchived":1,"isSubagent":0,"hasPendingPlan":true}');
        INSERT INTO cursorDiskKV VALUES ('composerData:agent','{"status":"generating"}');
        """)
    let reader = RecentSessions(home: db.home)
    let snapshot = await reader.snapshot(now: clock)
    #expect(snapshot.warnings.isEmpty)
    #expect(snapshot.rows.count == 2)
    #expect(snapshot.rows.first { $0.id.id == "agent" }?.state == .running)
    #expect(snapshot.rows.first { $0.id.id == "plan" }?.state == .needsYou(.plan))
    try db.execute(cursorDB, """
        INSERT INTO composerHeaders VALUES
          ('{"composerId":"ambiguous","createdAt":1799999990000,"hasPendingPlan":true}'),
          ('incomplete');
        """)
    let partial = await reader.snapshot(now: clock)
    #expect(partial.warnings == [.cursor])
    #expect(partial.rows.count == 2)
}

@Test func cursorHandlesRenamedFieldsAndMissingDetails() async throws {
    let db = Catalogs()
    try db.cursor()
    try db.execute(cursorDB, """
        ALTER TABLE composerHeaders RENAME COLUMN composerId TO composer_id;
        ALTER TABLE composerHeaders RENAME COLUMN isSubagent TO is_subagent;
        ALTER TABLE composerHeaders DROP COLUMN lastUpdatedAt;
        """)
    let reader = RecentSessions(home: db.home)
    let renamed = await reader.snapshot(now: clock)
    #expect(renamed.warnings.isEmpty)
    #expect(renamed.rows.count == 4)
    try db.execute(cursorDB, "DROP TABLE cursorDiskKV")
    let partial = await reader.snapshot(now: clock)
    #expect(partial.warnings == [.cursor])
    #expect(Set(partial.rows.map(\.id.id)) == ["blocked", "plan"])
    try db.execute(cursorDB, """
        CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value);
        INSERT INTO cursorDiskKV VALUES ('composerData:same','{"status":"completed"}');
        """)
    let repaired = await reader.snapshot(now: clock)
    #expect(repaired.warnings.isEmpty)
    #expect(repaired.rows.first { $0.id.id == "same" }?.state == .ready(stoppedEarly: false))
}
