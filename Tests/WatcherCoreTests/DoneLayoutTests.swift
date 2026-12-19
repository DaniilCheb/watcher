import Foundation
import Testing
@testable import WatcherCore

private func reviews(_ count: Int) -> [Row] {
    // A provider can give several sessions the same update time.
    (0..<count).map { index in
        Row(id: SessionKey(app: .codex, id: String(index)), title: "Test", project: "Test",
            state: .ready(stoppedEarly: false), since: Date(timeIntervalSince1970: 100))
    }
}

@MainActor @Test func doneKeepsOriginalPositionUntilDissolveEnds() {
    let rows = reviews(16)
    let list = SessionList(rows: rows)
    list.markDone(rows[1])
    let displayed = list.displayedModel(finishing: [rows[1]])
    #expect(displayed.ready.prefix(12) == rows.prefix(12))
    #expect(list.displayedModel(finishing: []).ready.prefix(12).last == rows[12])
}

@MainActor @Test func rapidDoneAndUndoPreserveOrderDuringDissolve() {
    let rows = reviews(6)
    let list = SessionList(rows: rows)
    let outgoing = [rows[4], rows[1]]
    for row in outgoing { list.markDone(row) }
    #expect(list.displayedModel(finishing: outgoing).ready == rows)
    list.undoDone()
    #expect(list.displayedModel(finishing: outgoing).ready == rows)
    #expect(list.model.ready == rows.filter { $0 != rows[4] })
}

@MainActor @Test func refreshReplacesDissolvingReviewWithNewTurn() {
    let rows = reviews(3)
    let list = SessionList(rows: rows)
    list.markDone(rows[1])
    var newer = rows[1]
    newer.since += 1
    newer.state = .running
    list.update([rows[0], newer, rows[2]])
    let displayed = list.displayedModel(finishing: [rows[1]])
    #expect(displayed.ready == [rows[0], rows[2]])
    #expect(displayed.running == [newer])
}
