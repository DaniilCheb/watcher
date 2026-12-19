import Foundation

/// How much of a usage limit is used, as Watcher last saw it on this Mac.
public struct Usage: Equatable, Sendable {
    /// Nil until Codex has logged its usage.
    public var codex: CodexUsage?
    /// Nil until Watcher has seen Claude.
    public var claude: ClaudeUsage?

    public init(codex: CodexUsage? = nil, claude: ClaudeUsage? = nil) {
        self.codex = codex
        self.claude = claude
    }
}

public struct UsageWindow: Equatable, Sendable {
    public var usedPercent: Double
    public var minutes: Int?
    public var resetsAt: Date?
    /// The reset time has passed since the usage was logged.
    public var hasReset = false

    public init(usedPercent: Double, minutes: Int?, resetsAt: Date?) {
        self.usedPercent = usedPercent
        self.minutes = minutes
        self.resetsAt = resetsAt
    }

    public var percent: Int { Int(usedPercent.rounded()) }
    /// What is left of the limit, as Watcher shows it.
    public var percentLeft: Int { max(0, 100 - percent) }
    var shareLeft: Double { max(0, 100 - usedPercent) / 100 }

    public var name: String {
        switch minutes {
        case 300: "5-hour"
        case 10080: "Weekly"
        case let minutes? where minutes > 0 && minutes % 1440 == 0: "\(minutes / 1440)-day"
        case let minutes? where minutes > 0 && minutes % 60 == 0: "\(minutes / 60)-hour"
        case let minutes? where minutes > 0: "\(minutes)-minute"
        default: ""
        }
    }

    func current(now: Date) -> UsageWindow {
        guard let resetsAt, resetsAt <= now else { return self }
        var window = UsageWindow(usedPercent: 0, minutes: minutes, resetsAt: nil)
        window.hasReset = true
        return window
    }
}

/// Codex logs its usage with each reply.
public struct CodexUsage: Equatable, Sendable {
    public var primary: UsageWindow
    public var secondary: UsageWindow?
    public var limitReached: Bool
    public var recordedAt: Date

    public init(primary: UsageWindow, secondary: UsageWindow?, limitReached: Bool, recordedAt: Date) {
        self.primary = primary
        self.secondary = secondary
        self.limitReached = limitReached
        self.recordedAt = recordedAt
    }

    public var percent: Int { primary.percent }
    public var isFull: Bool { limitReached || primary.usedPercent >= 100 }
    public var left: Int { isFull ? 0 : primary.percentLeft }
    public var fill: Double { isFull ? 0 : primary.shareLeft }

    /// "Weekly left · Tue": the period and when it resets, plus the second period when the plan has one.
    public var detail: String {
        var parts = primary.name.isEmpty ? ["Left"] : ["\(primary.name) left"]
        if primary.hasReset { parts.append("reset") } else if let resets = primary.resetsAt { parts.append(resetDay(resets)) }
        if let secondary { parts.append("\(secondary.name) \(secondary.percentLeft)% left") }
        return parts.joined(separator: " · ")
    }

    /// Applies resets that have passed since the usage was logged.
    public func current(now: Date) -> CodexUsage {
        let primary = primary.current(now: now)
        return CodexUsage(primary: primary, secondary: secondary?.current(now: now),
                          limitReached: limitReached && !primary.hasReset, recordedAt: recordedAt)
    }
}

/// Claude's usage: the figures the Watcher mod for Claude saves, plus the stops caused by a limit.
public struct ClaudeUsage: Equatable, Sendable {
    public var limitedUntil: Date?
    public var fiveHour: UsageWindow?
    public var weekly: UsageWindow?

    public init(limitedUntil: Date?, fiveHour: UsageWindow? = nil, weekly: UsageWindow? = nil) {
        self.limitedUntil = limitedUntil
        self.fiveHour = fiveHour
        self.weekly = weekly
    }

    /// The window closest to its limit; weekly on a tie.
    public var main: UsageWindow? {
        [weekly, fiveHour].compactMap { $0 }.max { $0.usedPercent < $1.usedPercent }
    }

    public var isFull: Bool { limitedUntil != nil || (main?.usedPercent ?? 0) >= 100 }
    /// Nil without figures from the mod.
    public var left: Int? { main.map { isFull ? 0 : $0.percentLeft } }
    public var fill: Double { isFull ? 0 : main?.shareLeft ?? 0 }

    /// "Weekly left · Thu" for the window closest to its limit, or the limit hit.
    public var detail: String {
        if let limitedUntil { return "Limited until \(shortTime(limitedUntil))" }
        guard let main else { return "No limit hit" }
        var parts = ["\(main.name) left"]
        if main.hasReset { parts.append("reset") } else if let resets = main.resetsAt { parts.append(resetDay(resets)) }
        return parts.joined(separator: " · ")
    }

    /// Applies resets that have passed since the figures were saved.
    public func current(now: Date) -> ClaudeUsage {
        ClaudeUsage(limitedUntil: limitedUntil, fiveHour: fiveHour?.current(now: now), weekly: weekly?.current(now: now))
    }
}

/// "17:00" today, "Tue" on another day: short enough to keep a usage line on one line.
public func resetDay(_ date: Date) -> String {
    Calendar.current.isDateInToday(date) ? shortTime(date) : date.formatted(.dateTime.weekday(.abbreviated))
}

/// "17:00" today, "Tue 07:59" on another day, in the user's locale.
public func shortTime(_ date: Date) -> String {
    date.formatted(Calendar.current.isDateInToday(date)
        ? .dateTime.hour().minute() : .dateTime.weekday(.abbreviated).hour().minute())
}
