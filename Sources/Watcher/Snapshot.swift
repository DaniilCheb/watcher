import AppKit
import SwiftUI
import WatcherCore

/// `--snapshot <file.png> [scenario]` draws the list to a file, for comparing with the design.
@MainActor
enum Snapshot {
    static func write(to url: URL, scenario: String?) {
        let list = SessionList(rows: rows(scenario))
        if scenario == "done" { list.markDone(list.model.ready[0]) }
        if scenario == "mixed" || scenario == "usage" {
            let weekly = UsageWindow(usedPercent: 22, minutes: 10080, resetsAt: .now.addingTimeInterval(5 * 86400))
            let codex = CodexUsage(primary: weekly, secondary: nil, limitReached: false, recordedAt: .now)
            let claude = ClaudeUsage(limitedUntil: scenario == "mixed" ? .now.addingTimeInterval(2 * 3600) : nil,
                                     fiveHour: UsageWindow(usedPercent: 11, minutes: 300, resetsAt: .now.addingTimeInterval(2 * 3600)),
                                     weekly: UsageWindow(usedPercent: 70, minutes: 10080, resetsAt: .now.addingTimeInterval(29 * 3600)))
            list.update(SessionSnapshot(rows: rows(scenario), warnings: [], usage: Usage(codex: codex, claude: claude)))
        }
        let host = NSHostingView(rootView: VStack(alignment: .trailing, spacing: 12) {
            StatusPill(list: list) { _ in }
            ListView(list: list, maxHeight: scenario == "long" ? 600 : 1200)
        }.padding(20).background(Color(hex: 0xD3D2D0)))
        let window = NSWindow(contentRect: NSRect(x: -5000, y: -5000, width: 440, height: 900),
                              styleMask: .borderless, backing: .buffered, defer: false)
        window.contentView = host
        window.orderFrontRegardless()
        Task {
            try? await Task.sleep(for: .milliseconds(500))
            window.setContentSize(host.fittingSize)
            host.layoutSubtreeIfNeeded()
            let size = host.bounds.size
            guard let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width * 2), pixelsHigh: Int(size.height * 2),
                                                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                                colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) else { exit(1) }
            bitmap.size = size
            host.cacheDisplay(in: host.bounds, to: bitmap)
            do { try bitmap.representation(using: .png, properties: [:])?.write(to: url) } catch { exit(1) }
            exit(0)
        }
    }

    private static func rows(_ scenario: String?) -> [Row] {
        let sample = sampleRows(now: .now)
        func make(_ id: String, _ state: SessionState, _ summary: String? = nil) -> Row {
            Row(id: SessionKey(app: .claude, id: id), title: id, project: "arcade", branch: id == "Lost session" ? "feature/a-very-long-branch-name-that-cannot-fit" : nil, state: state, summary: summary, since: .now)
        }
        switch scenario {
        case "empty": return []
        case "running": return sample.filter { $0.state == .running }
        case "mixed":
            return sample.filter { $0.state == .running } + [
                make("Usage limit reached", .needsYou(.limit(resets: .now.addingTimeInterval(2 * 3600)))),
                make("A very long session title that cannot possibly fit on one line", .needsYou(.permission(tool: "Bash"))),
                make("Lost session", .unknown)
            ]
        case "long":
            return sample + (1...12).map {
                make("Finished \($0)", .ready(stoppedEarly: false), $0 == 1 ? nil : "A long summary that goes on well past the edge of the row and gets cut")
            }
        default: return sample
        }
    }
}
