import Foundation

/// Made-up sessions matching the approved design.
public func sampleRows(now: Date) -> [Row] {
    func row(_ app: AgentApp, _ title: String, _ project: String, _ state: SessionState, minutes: Double, _ summary: String? = nil) -> Row {
        Row(id: SessionKey(app: app, id: title), title: title, project: project, state: state,
            summary: summary, since: now.addingTimeInterval(-minutes * 60))
    }
    return [
        row(.claude, "Booking time edit", "bookings", .needsYou(.question), minutes: 3),
        row(.codex, "Avatar screen PR review", "arcade", .ready(stoppedEarly: false), minutes: 120, "Left two comments on the pull request"),
        row(.claude, "Online players logs", "arcade", .ready(stoppedEarly: false), minutes: 60, "Found the cause, fix not applied yet"),
        row(.codex, "Cosmetic assets PR", "arcade", .ready(stoppedEarly: false), minutes: 20, "Opened the PR, tests pass"),
        row(.claude, "FPS regression", "arcade", .running, minutes: 4),
        row(.codex, "Services navigation overflow", "bookings", .running, minutes: 12)
    ]
}
