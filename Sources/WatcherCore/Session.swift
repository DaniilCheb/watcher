import Foundation

public enum AgentApp: String, Codable, Sendable {
    case claude, codex, cursor, antigravity

    public var name: String {
        switch self {
        case .claude: "Claude"
        case .codex: "Codex"
        case .cursor: "Cursor"
        case .antigravity: "Antigravity"
        }
    }
}

public struct SessionKey: Hashable, Codable, Sendable {
    public var app: AgentApp
    public var id: String

    public init(app: AgentApp, id: String) {
        self.app = app
        self.id = id
    }
}

public enum Reason: Codable, Equatable, Sendable {
    case question, permission(tool: String?), error
    /// The turn is over, but it ended with a question. Unlike `question`, nothing is blocked mid-turn.
    case reply
    case decision, plan
    /// The turn was cut short by a usage limit. `resets` is nil once the limit has reset, or if it's unknown.
    case limit(resets: Date?)
}

public enum SessionState: Codable, Equatable, Sendable {
    case running, needsYou(Reason), ready(stoppedEarly: Bool), unknown
}
