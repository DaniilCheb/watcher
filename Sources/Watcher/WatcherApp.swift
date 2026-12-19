import AppKit
import SwiftUI
import WatcherCore

@main
enum WatcherApp {
    @MainActor static func main() {
        let delegate = AppDelegate()
        let app = NSApplication.shared
        app.delegate = delegate
        app.setActivationPolicy(.accessory)
        withExtendedLifetime(delegate) { app.run() }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let sample = CommandLine.arguments.contains("--sample")
    private lazy var list = SessionList(doneFile: sample ? nil : .applicationSupportDirectory.appending(path: "Watcher/done.json"))
    private lazy var sessions = RecentSessions(reviewFile: .applicationSupportDirectory.appending(path: "Watcher/reviews.json"))
    private var menuBar: MenuBarController?
    private var refreshing = false
    private var hasLoaded = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        UserDefaults.standard.register(defaults: [CompletionSound.preference: true])
        let arguments = CommandLine.arguments
        if let flag = arguments.firstIndex(of: "--snapshot"), arguments.indices.contains(flag + 1) {
            Snapshot.write(to: URL(fileURLWithPath: arguments[flag + 1]), scenario: arguments.dropFirst(flag + 2).first)
            return
        }
        if sample { list.update(sampleRows(now: .now)) }
        menuBar = MenuBarController(list: list) { [weak self] in self?.refresh() }
        guard !sample else { return }
        Task {
            while true {
                refresh()
                try? await Task.sleep(for: .seconds(10))
            }
        }
    }

    private func refresh() {
        guard !sample, !refreshing else { return }
        refreshing = true
        Task {
            let snapshot = await sessions.snapshot()
            let stagger = hasLoaded && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
            let finished = list.update(snapshot, arrivalInterval: stagger ? .milliseconds(420) : .zero)
            if finished && UserDefaults.standard.bool(forKey: CompletionSound.preference) {
                CompletionSound.play()
            }
            hasLoaded = true
            refreshing = false
        }
    }
}
