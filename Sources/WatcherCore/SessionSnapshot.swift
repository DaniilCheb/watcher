import Foundation

public enum SessionWarning: String, Sendable, CaseIterable {
    case claude = "Some Claude sessions couldn’t be read."
    case codex = "The Codex session database couldn’t be read."
    case codexFallback = "Using Codex logs from the last 7 days. Some sessions may be missing."
    case codexLog = "Some Codex session logs couldn’t be read."
    case cloud = "Codex cloud status may be incomplete."
    case cursor = "Some Cursor sessions couldn’t be read."
    case antigravity = "Some Antigravity sessions couldn’t be read."
    case missing = "Start a session in Claude, Codex, Cursor or Antigravity."
    case unknown = "Some sessions have an unknown status."
    case saved = "Watcher couldn’t save your review list."

    public var message: String { rawValue }
}

public struct SessionSnapshot: Sendable {
    public let rows: [Row]
    public let warnings: [SessionWarning]
    public let usage: Usage

    public init(rows: [Row], warnings: [SessionWarning], usage: Usage = Usage()) {
        self.rows = rows
        self.warnings = warnings
        self.usage = usage
    }
}
