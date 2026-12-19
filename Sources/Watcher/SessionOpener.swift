import AppKit
import WatcherCore

@MainActor
enum SessionOpener {
    /// Opens the session in its own app, or just the app when there is no link for it.
    static func open(_ row: Row) {
        let bundleID = switch row.id.app {
        case .claude: "com.anthropic.claudefordesktop"
        case .codex: "com.openai.codex"
        case .cursor: "com.todesktop.230313mzl4w4u92"
        case .antigravity: "com.google.antigravity"
        }
        guard let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID) else { return }
        let configuration = NSWorkspace.OpenConfiguration()
        if let link = row.link {
            NSWorkspace.shared.open([link], withApplicationAt: app, configuration: configuration)
        } else {
            NSWorkspace.shared.openApplication(at: app, configuration: configuration)
        }
    }
}
