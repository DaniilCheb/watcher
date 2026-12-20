import Foundation
import Observation

/// Saved when a session is marked done. Holds no titles or text.
private struct DoneMark: Codable {
    var key: SessionKey
    var since: Date
    var at: Date

    /// Apps can save a finished session's times a little late, so a finished row only counts as new
    /// when it finished after Done was pressed.
    func isOutdated(by row: Row) -> Bool {
        row.since > (row.canBeDone ? max(since, at) : since)
    }
}

/// What the interface shows. Done marks are saved to `doneFile`, or kept only in memory without one.
@MainActor @Observable
public final class SessionList {
    public private(set) var model: ListModel
    public private(set) var warnings: [SessionWarning] = []
    public private(set) var usage = Usage()
    private var saveFailed = false
    public var notices: [SessionWarning] { warnings + (saveFailed && !warnings.contains(.saved) ? [.saved] : []) }
    public var hasWarning: Bool { notices.contains { $0 != .codexFallback } }

    public var spokenSummary: String {
        if notices.isEmpty { return model.spokenSummary }
        let status = notices.map(\.message).joined(separator: " ")
        return model.needsYou.isEmpty && model.ready.isEmpty && model.runningCount == 0
            ? status : "\(status) \(model.spokenSummary)"
    }

    /// The row most recently marked done, while Undo is still offered.
    public private(set) var undoable: Row?

    @ObservationIgnored private var rows: [Row]
    @ObservationIgnored private var lastPoll: Date?
    @ObservationIgnored private var done: [SessionKey: DoneMark] = [:]
    @ObservationIgnored private let doneFile: URL?
    @ObservationIgnored private let clock: () -> Date
    @ObservationIgnored private let undoWindow: Duration
    @ObservationIgnored private var expiry: Task<Void, Never>?
    @ObservationIgnored private var arrivals: Task<Void, Never>?
    @ObservationIgnored private var pending = Set<SessionKey>()

    public init(rows: [Row] = [], undoWindow: Duration = .seconds(5), doneFile: URL? = nil, clock: @escaping () -> Date = { .now }) {
        self.rows = rows
        self.undoWindow = undoWindow
        self.doneFile = doneFile
        self.clock = clock
        if let data = doneFile.flatMap({ try? Data(contentsOf: $0) }),
           let saved = try? JSONDecoder().decode([DoneMark].self, from: data) {
            done = Dictionary(saved.map { ($0.key, $0) }, uniquingKeysWith: { $1 })
        }
        model = ListModel(rows: [])
        update(rows)
    }

    /// One signal per poll, even if several agents finish together. Compare raw rows
    /// so panel animations, opening the menu and Undo cannot trigger a chime.
    @discardableResult
    public func update(_ snapshot: SessionSnapshot, arrivalInterval: Duration = .zero) -> Bool {
        let now = clock()
        let previousPoll = lastPoll
        lastPoll = now
        let previous = rows
        if warnings != snapshot.warnings { warnings = snapshot.warnings }
        if usage != snapshot.usage { usage = snapshot.usage }
        update(snapshot.rows, arrivalInterval: arrivalInterval)
        guard let previousPoll else { return false }

        // A whole turn can fit between polls. Count recent completion timestamps too,
        // without playing a backlog after wake or replaying a late summary.
        let cutoff = max(previousPoll, now - 30)
        let prior = Dictionary(previous.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return rows.contains { row in
            guard done[row.id] == nil,
                  row.state == .ready(stoppedEarly: false) || row.state == .needsYou(.reply)
            else { return false }
            let old = prior[row.id]
            if old?.state == .running { return true }
            return row.since > cutoff && row.since <= now && row.since > (old?.since ?? .distantPast)
        }
    }

    public func update(_ rows: [Row], arrivalInterval: Duration = .zero) {
        arrivals?.cancel()
        pending.removeAll()
        if arrivalInterval > .zero {
            let known = Set(self.rows.map(\.id))
            let newRuns = rows.filter { $0.state == .running && !known.contains($0.id) }
                .sorted { $0.since < $1.since }
            // Reveal the oldest first. Never delay existing sessions or requests for input.
            let later = newRuns.dropFirst().map(\.id)
            if !later.isEmpty {
                pending = Set(later)
                arrivals = Task { [weak self] in
                    // Bound the delay for a large batch to two intervals.
                    for (index, id) in later.prefix(2).enumerated() {
                        do { try await Task.sleep(for: arrivalInterval) } catch { return }
                        guard let self, !Task.isCancelled else { return }
                        if index == 0 { pending.remove(id) } else { pending.removeAll() }
                        refresh()
                    }
                }
            }
        }
        self.rows = rows
        // A session that did something new after Done comes back for good.
        let outdated = rows.filter { done[$0.id]?.isOutdated(by: $0) == true }
        if !outdated.isEmpty {
            for row in outdated { done[row.id] = nil }
            save()
        }
        refresh()
    }

    public func markDone(_ row: Row) {
        guard row.canBeDone, rows.contains(row) else { return }
        done[row.id] = DoneMark(key: row.id, since: row.since, at: clock())
        save()
        clearUndo()
        refresh()
        undoable = row
        expiry = Task { [weak self, undoWindow] in
            try? await Task.sleep(for: undoWindow)
            guard !Task.isCancelled else { return }
            self?.undoable = nil
        }
    }

    public func undoDone() {
        guard let row = undoable else { return }
        done[row.id] = nil
        save()
        clearUndo()
        refresh()
    }

    public func showDoneAgain() {
        done = [:]
        save()
        clearUndo()
        refresh()
    }

    /// Keep a dissolving result in its original slot, even among identical timestamps.
    /// A newer turn or Undo always wins over the outgoing version of that session.
    public func displayedModel(finishing: [Row]) -> ListModel {
        guard !finishing.isEmpty else { return model }
        var outgoing = Dictionary(finishing.map { ($0.id, $0) }, uniquingKeysWith: { _, latest in latest })
        var visible: [Row] = []
        for row in rows {
            let previous = outgoing.removeValue(forKey: row.id)
            if isVisible(row) { visible.append(row) }
            else if let previous { visible.append(previous) }
        }
        // A refresh can drop a session before the particle animation ends.
        return ListModel(rows: visible + finishing.filter { outgoing[$0.id] != nil })
    }

    private func isVisible(_ row: Row) -> Bool {
        done[row.id] == nil && !pending.contains(row.id)
    }

    private func refresh() {
        let new = ListModel(rows: rows.filter { isVisible($0) })
        if new != model { model = new }
    }

    private func save() {
        guard let doneFile else { return }
        do {
            try FileManager.default.createDirectory(at: doneFile.deletingLastPathComponent(), withIntermediateDirectories: true)
            try JSONEncoder().encode(Array(done.values)).write(to: doneFile, options: .atomic)
            saveFailed = false
        } catch {
            saveFailed = true
            NSLog("Watcher couldn't save Done marks: %@", error.localizedDescription)
        }
    }

    private func clearUndo() {
        expiry?.cancel()
        expiry = nil
        undoable = nil
    }
}
