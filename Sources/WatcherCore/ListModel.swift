import Foundation

public struct Row: Identifiable, Equatable, Sendable {
    public var id: SessionKey
    public var title: String
    public var project: String
    /// The git branch the agent works in. Nil on the main branch, outside git, or when the app doesn't save it.
    public var branch: String?
    public var state: SessionState
    /// The agent's own summary. Only shown on finished rows.
    public var summary: String?
    public var since: Date
    /// Opens the session in its own app.
    public var link: URL?

    public init(id: SessionKey, title: String, project: String, branch: String? = nil, state: SessionState, summary: String? = nil, since: Date, link: URL? = nil) {
        self.id = id
        self.title = title
        self.project = project
        self.branch = branch
        self.state = state
        self.summary = summary
        self.since = since
        self.link = link
    }

    public var source: String { "\(project) · \(id.app.name)" }

    public var detail: String? {
        switch state {
        case .running: nil
        case .needsYou(.question), .needsYou(.reply): "Waiting for your answer"
        case .needsYou(.permission(let tool?)): "Waiting for permission to use \(tool)"
        case .needsYou(.permission(nil)): "Waiting for permission"
        case .needsYou(.decision): "Waiting for your input"
        case .needsYou(.plan): "Plan ready for review"
        case .needsYou(.error): "Stopped with an error"
        case .needsYou(.limit(let resets?)): "Usage limit until \(shortTime(resets))"
        case .needsYou(.limit(nil)): "Stopped at the usage limit"
        case .ready(stoppedEarly: true): "Stopped early"
        case .ready(stoppedEarly: false): summary
        case .unknown: "Status unknown"
        }
    }

    public var canBeDone: Bool {
        switch state {
        case .ready, .needsYou(.error), .needsYou(.reply), .needsYou(.limit): true
        default: false
        }
    }
}

public struct ListModel: Equatable, Sendable {
    /// Newest first.
    public let needsYou: [Row]
    /// Newest first.
    public let ready: [Row]
    /// Most recently started first, then rows whose status is unknown.
    public let running: [Row]

    public init(rows: [Row]) {
        let newestFirst = rows.sorted { $0.since > $1.since }
        needsYou = newestFirst.filter { if case .needsYou = $0.state { true } else { false } }
        ready = newestFirst.filter { if case .ready = $0.state { true } else { false } }
        running = newestFirst.filter { $0.state == .running }
            + newestFirst.filter { $0.state == .unknown }
    }

    public var isEmpty: Bool { needsYou.isEmpty && ready.isEmpty && running.isEmpty }

    /// Leaves out rows whose status is unknown.
    public var runningCount: Int { running.count { $0.state == .running } }

    public var spokenSummary: String {
        let parts = [(needsYou.count, "needs you"), (ready.count, "ready for review"), (runningCount, "running")]
            .filter { $0.0 > 0 }
            .map { "\($0.0) \($0.1)" }
        return parts.isEmpty ? "Nothing needs you" : parts.joined(separator: ", ")
    }
}

public func shortDuration(_ interval: TimeInterval) -> String {
    let minutes = Int(max(0, interval) / 60)
    if minutes < 1 { return "now" }
    if minutes < 60 { return "\(minutes)m" }
    if minutes < 24 * 60 { return "\(minutes / 60)h" }
    return "\(minutes / (24 * 60))d"
}
