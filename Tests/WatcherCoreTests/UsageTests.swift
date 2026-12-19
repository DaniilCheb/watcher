import Foundation
import Testing
@testable import WatcherCore

@Test func usageWindowNames() {
    func name(_ minutes: Int?) -> String { UsageWindow(usedPercent: 0, minutes: minutes, resetsAt: nil).name }
    #expect(name(300) == "5-hour")
    #expect(name(10080) == "Weekly")
    #expect(name(1440) == "1-day")
    #expect(name(120) == "2-hour")
    #expect(name(45) == "45-minute")
    #expect(name(nil) == "")
}

@Test func codexUsageText() {
    let now = Date.now
    let later = now.addingTimeInterval(3600)
    let weekly = UsageWindow(usedPercent: 22.4, minutes: 10080, resetsAt: later)
    let usage = CodexUsage(primary: weekly, secondary: nil, limitReached: false, recordedAt: now)
    #expect(usage.percent == 22)
    #expect(!usage.isFull)
    #expect(usage.left == 78)
    #expect(abs(usage.fill - 0.776) < 0.0001)
    #expect(usage.detail == "Weekly left · \(resetDay(later))")

    let both = CodexUsage(primary: UsageWindow(usedPercent: 100, minutes: 300, resetsAt: nil),
                          secondary: UsageWindow(usedPercent: 40, minutes: 10080, resetsAt: later),
                          limitReached: false, recordedAt: now)
    #expect(both.isFull)
    #expect(both.left == 0)
    #expect(both.fill == 0)
    #expect(both.detail == "5-hour left · Weekly 60% left")
    #expect(CodexUsage(primary: weekly, secondary: nil, limitReached: true, recordedAt: now).isFull)
}

@Test func usageAfterReset() {
    let now = Date.now
    let weekly = UsageWindow(usedPercent: 80, minutes: 10080, resetsAt: now.addingTimeInterval(-60))
    let usage = CodexUsage(primary: weekly, secondary: nil, limitReached: true, recordedAt: now.addingTimeInterval(-7200))
        .current(now: now)
    #expect(usage.percent == 0)
    #expect(!usage.isFull)
    #expect(usage.left == 100)
    #expect(usage.detail == "Weekly left · reset")
}

@Test func claudeUsageText() {
    let later = Date.now.addingTimeInterval(3600)
    #expect(ClaudeUsage(limitedUntil: nil).detail == "No limit hit")
    #expect(ClaudeUsage(limitedUntil: later).detail == "Limited until \(shortTime(later))")
}

@Test func shortTimeShowsTheDayOnlyWhenNotToday() {
    let today = Calendar.current.date(bySettingHour: 23, minute: 59, second: 0, of: .now)!
    let other = Calendar.current.date(byAdding: .day, value: 2, to: today)!
    #expect(shortTime(today) == today.formatted(.dateTime.hour().minute()))
    #expect(shortTime(other) == other.formatted(.dateTime.weekday(.abbreviated).hour().minute()))
}

@Test func claudeUsageWithFigures() {
    let now = Date.now
    let later = now.addingTimeInterval(3600)
    let five = UsageWindow(usedPercent: 11, minutes: 300, resetsAt: later)
    let week = UsageWindow(usedPercent: 70.4, minutes: 10080, resetsAt: later)
    let usage = ClaudeUsage(limitedUntil: nil, fiveHour: five, weekly: week)
    // The window closest to its limit leads.
    #expect(usage.left == 30)
    #expect(usage.detail == "Weekly left · \(resetDay(later))")
    #expect(ClaudeUsage(limitedUntil: nil, fiveHour: UsageWindow(usedPercent: 90, minutes: 300, resetsAt: later), weekly: week).detail == "5-hour left · \(resetDay(later))")
    #expect(abs(usage.fill - 0.296) < 0.0001)
    #expect(!usage.isFull)

    #expect(ClaudeUsage(limitedUntil: nil, fiveHour: five, weekly: nil).left == 89)
    #expect(ClaudeUsage(limitedUntil: nil).left == nil)
    #expect(ClaudeUsage(limitedUntil: nil).fill == 0)

    // A limit hit wins over the figures.
    let limited = ClaudeUsage(limitedUntil: later, fiveHour: UsageWindow(usedPercent: 100, minutes: 300, resetsAt: later), weekly: week)
    #expect(limited.isFull)
    #expect(limited.fill == 0)
    #expect(limited.left == 0)
    #expect(limited.detail == "Limited until \(shortTime(later))")
}

@Test func claudeUsageAfterReset() {
    let now = Date.now
    let five = UsageWindow(usedPercent: 90, minutes: 300, resetsAt: now.addingTimeInterval(-60))
    let week = UsageWindow(usedPercent: 40, minutes: 10080, resetsAt: now.addingTimeInterval(86400))
    let usage = ClaudeUsage(limitedUntil: nil, fiveHour: five, weekly: week).current(now: now)
    #expect(usage.fiveHour?.percent == 0)
    #expect(usage.left == 60)
}

@Test func resetDayShowsTheTimeOnlyToday() {
    let today = Calendar.current.date(bySettingHour: 23, minute: 59, second: 0, of: .now)!
    let other = Calendar.current.date(byAdding: .day, value: 2, to: today)!
    #expect(resetDay(today) == shortTime(today))
    #expect(resetDay(other) == other.formatted(.dateTime.weekday(.abbreviated)))
}
