import Foundation
import Testing
@testable import WatcherCore

private let now = Date(timeIntervalSince1970: 1_800_000_000)

private func row(_ id: String, _ state: SessionState, minutes: Double = 1, summary: String? = nil) -> Row {
    Row(id: SessionKey(app: .claude, id: id), title: id, project: "arcade", state: state,
        summary: summary, since: now.addingTimeInterval(-minutes * 60))
}

@Test func groupsAndSorts() {
    let model = ListModel(rows: [
        row("new", .ready(stoppedEarly: false), minutes: 1), row("old", .ready(stoppedEarly: true), minutes: 9),
        row("lost", .unknown, minutes: 0), row("early", .running, minutes: 8), row("late", .running, minutes: 2),
        row("ask", .needsYou(.question), minutes: 1), row("failed", .needsYou(.error), minutes: 5)
    ])
    #expect(model.needsYou.map(\.title) == ["ask", "failed"])
    #expect(model.ready.map(\.title) == ["new", "old"])
    #expect(model.running.map(\.title) == ["late", "early", "lost"])
    #expect(model.runningCount == 2)
    #expect(model.spokenSummary == "2 needs you, 2 ready for review, 2 running")
}

@Test func emptyList() {
    #expect(ListModel(rows: []).isEmpty)
    #expect(ListModel(rows: []).spokenSummary == "Nothing needs you")
}

@MainActor @Test func runningArrivalsAreOldestFirstWithMatchingCounts() async throws {
    let first = row("first", .running, minutes: 2)
    let second = row("second", .running)
    let waiting = row("question", .needsYou(.question))
    let complete = row("finished", .ready(stoppedEarly: false))
    let list = SessionList()
    list.update([second, waiting, complete, first], arrivalInterval: .milliseconds(20))
    #expect(list.model.running == [first])
    #expect(list.model.spokenSummary == "1 needs you, 1 ready for review, 1 running")
    list.markDone(complete)
    #expect(list.model.running == [first])
    for _ in 0..<50 where list.model.runningCount < 2 { try await Task.sleep(for: .milliseconds(10)) }
    #expect(list.model.running == [second, first])
    #expect(list.model.spokenSummary == "1 needs you, 2 running")
    list.undoDone()
    #expect(list.model.ready == [complete])
    list.update([first, second], arrivalInterval: .seconds(1))
    #expect(list.model.running == [second, first])
}

@MainActor @Test func refreshedStatusSupersedesAPendingArrival() async throws {
    let older = row("older", .running, minutes: 3)
    let newer = row("newer", .running)
    let list = SessionList()
    list.update([older, newer], arrivalInterval: .milliseconds(20))
    let waiting = row("newer", .needsYou(.question))
    list.update([waiting], arrivalInterval: .milliseconds(20))
    try await Task.sleep(for: .milliseconds(60))
    #expect(list.model == ListModel(rows: [waiting]))
}

@MainActor @Test func startupAndExistingSessionsStayVisible() {
    let current = row("current", .running)
    let more = [row("new", .running), row("newest", .running, minutes: 0)]
    let list = SessionList(rows: [current] + more)
    #expect(list.model.runningCount == 3)
    list.update([row("current", .ready(stoppedEarly: false))])
    list.update([current] + more, arrivalInterval: .seconds(1))
    #expect(list.model.running.contains(current))
    #expect(list.model.runningCount == 2)
    list.update([current] + more, arrivalInterval: .zero)
    #expect(list.model.runningCount == 3)
}

@MainActor @Test func burstRevealsAllRunsWithoutCountingUnknownSessions() async throws {
    let runs = (1...6).map { row("run-\($0)", .running, minutes: Double($0)) }
    let lost = row("unknown", .unknown)
    let list = SessionList()
    list.update(runs + [lost], arrivalInterval: .milliseconds(10))
    #expect(list.model.running == [runs[5], lost])
    #expect(list.model.runningCount == 1)
    for _ in 0..<50 where list.model.runningCount < runs.count { try await Task.sleep(for: .milliseconds(10)) }
    #expect(list.model.running == runs + [lost])
    #expect(list.model.runningCount == 6)
}

@Test func details() {
    #expect(row("a", .needsYou(.permission(tool: "Bash"))).detail == "Waiting for permission to use Bash")
    #expect(row("a", .needsYou(.permission(tool: nil))).detail == "Waiting for permission")
    #expect(row("a", .ready(stoppedEarly: false), summary: "Fixed it").detail == "Fixed it")
    #expect(row("a", .ready(stoppedEarly: false)).detail == nil)
    #expect(row("a", .ready(stoppedEarly: true), summary: "Fixed it").detail == "Stopped early")
    #expect(row("a", .unknown).detail == "Status unknown")
    let soon = Calendar.current.date(bySettingHour: 23, minute: 59, second: 0, of: .now)!
    #expect(row("a", .needsYou(.limit(resets: soon))).detail == "Usage limit until \(soon.formatted(date: .omitted, time: .shortened))")
    #expect(row("a", .needsYou(.limit(resets: nil))).detail == "Stopped at the usage limit")
}

@Test func onlyFinishedAndFailedCanBeDone() {
    #expect(row("a", .ready(stoppedEarly: false)).canBeDone)
    #expect(row("a", .needsYou(.error)).canBeDone)
    #expect(row("a", .needsYou(.reply)).canBeDone)
    #expect(row("a", .needsYou(.limit(resets: nil))).canBeDone)
    #expect(!row("a", .needsYou(.question)).canBeDone)
    #expect(!row("a", .running).canBeDone)
    #expect(!row("a", .unknown).canBeDone)
}

@Test(arguments: [(-5.0, "now"), (30, "now"), (240, "4m"), (5400, "1h"), (200_000, "2d")])
func durations(seconds: Double, text: String) {
    #expect(shortDuration(seconds) == text)
}

@MainActor @Test func doneThenUndoRestoresTheList() {
    let list = SessionList(rows: sampleRows(now: now))
    let before = list.model
    list.markDone(before.ready[1])
    #expect(list.model.ready.map(\.title) == ["Cosmetic assets PR", "Avatar screen PR review"])
    list.undoDone()
    #expect(list.model == before)
    #expect(list.undoable == nil)
}

@MainActor @Test func undoOffersOnlyTheLatestRow() {
    let list = SessionList(rows: sampleRows(now: now))
    let ready = list.model.ready
    list.markDone(ready[0])
    list.markDone(ready[1])
    list.undoDone()
    #expect(list.model.ready == [ready[1], ready[2]])
}

@MainActor @Test func runningCannotBeMarkedDone() {
    let list = SessionList(rows: sampleRows(now: now))
    let before = list.model
    list.markDone(before.running[0])
    #expect(list.model == before)
    #expect(list.undoable == nil)
}

@MainActor @Test func undoExpires() async throws {
    let list = SessionList(rows: sampleRows(now: now), undoWindow: .milliseconds(20))
    list.markDone(list.model.ready[0])
    #expect(list.undoable != nil)
    for _ in 0..<100 where list.undoable != nil { try await Task.sleep(for: .milliseconds(20)) }
    #expect(list.undoable == nil)
    list.undoDone()
    #expect(list.model.ready.count == 2)
}

@MainActor @Test func doneSurvivesRefreshUntilSomethingNewHappens() {
    let old = row("a", .ready(stoppedEarly: false), minutes: 5)
    let list = SessionList(rows: [old])
    list.markDone(old)
    list.update([old])
    #expect(list.model.isEmpty)
    #expect(list.undoable == old)
    list.update([row("a", .running, minutes: 1)])
    #expect(list.model.running.count == 1)
    list.update([old])
    #expect(list.model.ready == [old])
}

@MainActor @Test func lateSavedTimesDoNotBringDoneBack() {
    let pressed = now
    let list = SessionList(rows: [row("a", .ready(stoppedEarly: false), minutes: 5)], clock: { pressed })
    list.markDone(list.model.ready[0])
    list.update([row("a", .ready(stoppedEarly: false), minutes: 0.1)])
    #expect(list.model.isEmpty)
    list.update([row("a", .ready(stoppedEarly: false), minutes: -2)])
    #expect(list.model.ready.count == 1)
}

@MainActor @Test func doneSurvivesQuitting() {
    let file = FileManager.default.temporaryDirectory.appending(path: "watcher-\(UUID())/done.json")
    defer { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) }
    let rows = [row("a", .ready(stoppedEarly: false), minutes: 5), row("b", .ready(stoppedEarly: false), minutes: 4)]
    func launch() -> SessionList { SessionList(rows: rows, doneFile: file, clock: { now }) }
    let first = launch()
    first.markDone(rows[0])
    let second = launch()
    #expect(second.model.ready == [rows[1]])
    second.markDone(rows[1])
    second.undoDone()
    #expect(launch().model.ready == [rows[1]])
    second.showDoneAgain()
    #expect(launch().model.ready == [rows[1], rows[0]])
}

@MainActor @Test func damagedDoneFileIsIgnored() throws {
    let file = FileManager.default.temporaryDirectory.appending(path: "watcher-\(UUID()).json")
    defer { try? FileManager.default.removeItem(at: file) }
    try Data("{".utf8).write(to: file)
    #expect(SessionList(rows: [row("a", .ready(stoppedEarly: false))], doneFile: file).model.ready.count == 1)
}

@MainActor @Test func aStaleButtonCannotDismissANewerTurn() {
    let old = row("same", .ready(stoppedEarly: false), minutes: 5)
    let fresh = row("same", .ready(stoppedEarly: false), minutes: 1)
    let list = SessionList(rows: [old])
    list.update([fresh])
    list.markDone(old)
    #expect(list.model.ready == [fresh])
    #expect(list.undoable == nil)
}

@MainActor @Test func completionSoundOnlyForSuccessfulTransitions() {
    let list = SessionList()
    func poll(_ state: SessionState) -> Bool {
        list.update(SessionSnapshot(rows: [row("thread", state)], warnings: []))
    }
    #expect(!poll(.ready(stoppedEarly: false)))
    #expect(!poll(.running))
    #expect(!poll(.running))
    #expect(poll(.ready(stoppedEarly: false)))
    #expect(!poll(.ready(stoppedEarly: false)))
    #expect(!poll(.needsYou(.reply)))
    #expect(!poll(.running))
    #expect(poll(.needsYou(.reply)))
    for state: SessionState in [.needsYou(.question), .needsYou(.permission(tool: nil)), .needsYou(.decision),
                               .needsYou(.error), .unknown, .ready(stoppedEarly: true)] {
        #expect(!poll(.running))
        #expect(!poll(state))
    }
}

@MainActor @Test func completionSoundCoalescesAgentsAndIgnoresUnrelatedRows() {
    let list = SessionList()
    let active = SessionSnapshot(rows: [row("one", .running), row("two", .running)], warnings: [])
    let ready = SessionSnapshot(rows: [row("one", .ready(stoppedEarly: false)), row("two", .needsYou(.reply))], warnings: [])
    #expect(!list.update(active))
    #expect(list.update(ready))
    list.markDone(ready.rows[0])
    list.undoDone()
    #expect(!list.update(ready))
    #expect(!list.update(active))
    var unrelated = row("one", .ready(stoppedEarly: false))
    unrelated.id.app = .cursor
    #expect(!list.update(SessionSnapshot(rows: [unrelated], warnings: [])))
    #expect(!list.update(ready))
}

@MainActor @Test func completionSoundCatchesQuickTurnsBetweenPolls() {
    var time = now
    let list = SessionList(clock: { time })
    func finished(_ id: String, _ date: Date) -> Row {
        var result = row(id, .ready(stoppedEarly: false))
        result.since = date
        return result
    }
    func poll(_ rows: [Row]) -> Bool {
        list.update(SessionSnapshot(rows: rows, warnings: []))
    }
    #expect(!poll([finished("old", now - 5)]))
    time = now + 10
    let quick = finished("quick", now + 4)
    #expect(poll([quick, finished("old", now - 5)]))
    time = now + 20
    #expect(!poll([quick, finished("old", now - 5)]))
    time = now + 30
    #expect(poll([quick, finished("old", now + 26)]))
    time = now + 300
    #expect(!poll([finished("backlog", now + 40)]))
}

@Test func newestTwelveReviewsAreVisibleFirst() {
    let model = ListModel(rows: (1...16).reversed().map { row(String($0), .ready(stoppedEarly: false), minutes: Double($0)) })
    #expect(model.ready.prefix(12).map(\.title) == (1...12).map(String.init))
    #expect(model.ready.dropFirst(12).map(\.title) == ["13", "14", "15", "16"])
}

@MainActor @Test func listKeepsTheLatestUsage() {
    let list = SessionList()
    #expect(list.usage == Usage())
    let usage = Usage(claude: ClaudeUsage(limitedUntil: nil))
    list.update(SessionSnapshot(rows: [], warnings: [], usage: usage))
    #expect(list.usage == usage)
}
