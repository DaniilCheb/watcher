import SwiftUI
import WatcherCore

/// Codex and Claude usage as rings. Claude's figures come from the Watcher mod for Claude;
/// without the mod its ring only shows a limit hit.
struct UsageView: View {
    let usage: Usage

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            if let codex = usage.codex {
                UsageItem(title: "Codex", detail: codex.detail, left: codex.left, fill: codex.fill, alert: codex.isFull)
            }
            if let claude = usage.claude {
                let item = UsageItem(title: "Claude", detail: claude.detail, left: claude.left,
                                     fill: claude.fill, alert: claude.isFull)
                // Without figures Claude's text is short: give the rest of the row to Codex.
                if claude.main == nil { item.fixedSize(horizontal: true, vertical: false) } else { item }
            }
        }
        .padding(.horizontal, 11)
    }
}

private struct UsageItem: View {
    let title, detail: String
    let left: Int?
    let fill: Double
    let alert: Bool

    var body: some View {
        HStack(alignment: .center, spacing: 9) {
            UsageGauge(fill: fill, alert: alert)
                .overlay {
                    if let left {
                        Text("\(left)").font(Theme.mono(9)).foregroundStyle(alert ? Theme.lampGlow : Theme.title)
                            .accessibilityLabel("\(left) percent left")
                    }
                }
                .frame(width: 30, height: 30)
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(Theme.text(12)).foregroundStyle(Theme.title).lineLimit(1)
                Text(detail).font(Theme.text(11)).foregroundStyle(alert ? Theme.lampGlow : Theme.detail)
                    .lineLimit(2).fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

/// A dial of 36 ticks, lit clockwise from the top for the share of the limit that is left.
/// At a limit hit no tick is lit and the whole dial turns a dim red.
private struct UsageGauge: View {
    let fill: Double
    let alert: Bool

    private static let ticks = 36
    private static let track = Color(hex: 0x2E353E)
    private static let lit = Color(hex: 0xE4E6E9)

    var body: some View {
        Canvas { context, size in
            // Drawn on Paper's 64-unit dial: ticks from radius 24 to 30.
            let scale = min(size.width, size.height) / 64
            let center = CGPoint(x: size.width / 2, y: size.height / 2)
            let litCount = Int((min(max(fill, 0), 1) * Double(Self.ticks)).rounded())
            for index in 0..<Self.ticks {
                let angle = Double(index) / Double(Self.ticks) * 2 * .pi
                let direction = CGPoint(x: sin(angle), y: -cos(angle))
                var tick = Path()
                tick.move(to: CGPoint(x: center.x + direction.x * 24 * scale, y: center.y + direction.y * 24 * scale))
                tick.addLine(to: CGPoint(x: center.x + direction.x * 30 * scale, y: center.y + direction.y * 30 * scale))
                let isLit = index < litCount
                context.stroke(tick, with: .color(isLit ? Self.lit : alert ? Theme.lamp.opacity(0.45) : Self.track),
                               style: StrokeStyle(lineWidth: (isLit ? 2.8 : 2.6) * scale, lineCap: .round))
            }
        }
        .accessibilityHidden(true)
    }
}
