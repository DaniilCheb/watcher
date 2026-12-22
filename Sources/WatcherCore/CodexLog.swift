import Foundation

/// Cache only the latest status, short summary and usage. Never retain full logs or prompts.
struct CodexLogReader {
    enum Turn {
        case started(Date), completed(Date, String?), aborted(Date)
    }

    private enum Event {
        case turn(Turn), usage(CodexUsage)
    }

    private struct Stamp: Equatable {
        let size, inode: UInt64
        let modified: Date
    }

    private struct Entry {
        let stamp: Stamp
        let turn: Turn?
        let usage: CodexUsage?
    }

    private var cache: [URL: Entry] = [:]

    mutating func retain(_ logs: Set<URL>) {
        cache = cache.filter { logs.contains($0.key) }
    }

    mutating func lastTurn(in url: URL) throws -> (Turn?, Date) {
        let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
        guard attributes[.type] as? FileAttributeType == .typeRegular,
              let size = attributes[.size] as? UInt64, let inode = attributes[.systemFileNumber] as? UInt64,
              let modified = attributes[.modificationDate] as? Date else { throw CocoaError(.fileReadUnknown) }
        let stamp = Stamp(size: size, inode: inode, modified: modified)
        if let entry = cache[url], entry.stamp == stamp { return (entry.turn, modified) }

        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        let (turn, usage) = try Self.scan(file, size: size)
        cache[url] = Entry(stamp: stamp, turn: turn, usage: usage)
        return (turn, modified)
    }

    /// The newest usage in the latest turn of a log already read by `lastTurn(in:)`.
    func usage(in url: URL) -> CodexUsage? { cache[url]?.usage }

    /// Stop at the latest turn's start: older usage is already superseded.
    private static func scan(_ file: FileHandle, size: UInt64) throws -> (Turn?, CodexUsage?) {
        var turn: Turn?
        var usage: CodexUsage?
        try file.readLinesBackwards(from: size) { line in
            switch try decode(line) {
            case .turn(let found)?:
                if turn != nil { return false }
                turn = found
                if usage != nil { return false }
                if case .started = found { return false }
            case .usage(let found)?:
                if usage == nil { usage = found }
                if turn != nil { return false }
            case nil: break
            }
            return true
        }
        return (turn, usage)
    }

    private static let turnTypes = ["task_started", "task_complete", "turn_aborted"]
    private static let markers = (turnTypes + ["rate_limits"]).map { Data($0.utf8) }

    private static func decode(_ line: Data) throws -> Event? {
        guard markers.contains(where: { line.range(of: $0) != nil }) else { return nil }
        // Ignore an incomplete write and try again after the file changes.
        guard let event = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
              event["type"] as? String == "event_msg",
              let payload = event["payload"] as? [String: Any],
              let type = payload["type"] as? String else { return nil }
        if type == "token_count" {
            // Codex also writes token counts without usage.
            guard let limits = payload["rate_limits"] as? [String: Any], let primary = window(limits["primary"]),
                  let at = try? date(event) else { return nil }
            return .usage(CodexUsage(primary: primary, secondary: window(limits["secondary"]),
                                     limitReached: limits["rate_limit_reached_type"] is String, recordedAt: at))
        }
        guard turnTypes.contains(type) else { return nil }
        let at = try date(event)
        switch type {
        case "task_started": return .turn(.started(at))
        case "task_complete": return .turn(.completed(at, (payload["last_agent_message"] as? String).map { oneLine($0, limit: 200) }))
        default: return .turn(.aborted(at))
        }
    }

    private static func date(_ event: [String: Any]) throws -> Date {
        guard let stamp = event["timestamp"] as? String else { throw CocoaError(.fileReadCorruptFile) }
        return try Date(stamp, strategy: .iso8601.year().month().day().time(includingFractionalSeconds: stamp.contains(".")))
    }

    private static func window(_ value: Any?) -> UsageWindow? {
        guard let window = value as? [String: Any], let used = window["used_percent"] as? NSNumber else { return nil }
        return UsageWindow(usedPercent: used.doubleValue, minutes: (window["window_minutes"] as? NSNumber)?.intValue,
                           resetsAt: (window["resets_at"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue) })
    }
}
