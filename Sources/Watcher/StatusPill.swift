import SwiftUI
import WatcherCore

struct StatusPill: View {
    let list: SessionList
    let onResize: (CGSize) -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let model = list.model
        HStack(spacing: 9) {
            if !list.notices.isEmpty {
                Image(systemName: list.hasWarning ? "exclamationmark.triangle.fill" : "info.circle")
                    .font(.system(size: 11))
                    .foregroundStyle(list.hasWarning ? Theme.warning : Theme.dim)
            }
            if !model.needsYou.isEmpty {
                count(model.needsYou.count, Theme.bright, spacing: 6) {
                    Circle().fill(Theme.gradient((0, 0xF0695E), (1, 0xDA4941))).frame(width: 7, height: 7)
                        .shadow(color: Color(hex: 0xDA4941).opacity(0.7), radius: 3)
                }
            }
            if !model.ready.isEmpty {
                count(model.ready.count, Theme.bright) { CheckIcon(size: 11, color: Theme.bright, weight: 2.4) }
            }
            if model.runningCount > 0 {
                count(model.runningCount, Theme.dim) {
                    Spinner(size: 11, color: Theme.dim, track: .white.opacity(0.2))
                }
                .transition(reduceMotion ? .identity : .opacity.combined(with: .offset(x: 4)))
            }
            if list.notices.isEmpty && model.needsYou.isEmpty && model.ready.isEmpty && model.runningCount == 0 {
                CheckIcon(size: 11, color: Theme.source, weight: 2.4)
            }
        }
        .padding(.horizontal, 9)
        .frame(height: 20)
        .background {
            // Two fills, because a stroked capsule leaves small ticks at its ends.
            Capsule().fill(Theme.edge)
            Capsule().inset(by: 1).fill(Theme.pill)
        }
        .fixedSize()
        .animation(reduceMotion ? nil : .smooth(duration: 0.24), value: model.runningCount)
        .onGeometryChange(for: CGSize.self, of: \.size, action: onResize)
    }

    private func count(_ value: Int, _ color: Color, spacing: CGFloat = 5, @ViewBuilder icon: () -> some View) -> some View {
        HStack(spacing: spacing) {
            icon()
            Text("\(value)")
                .font(Theme.mono(11))
                .foregroundStyle(color)
                .contentTransition(reduceMotion ? .identity : .numericText(value: Double(value)))
                .animation(reduceMotion ? nil : .smooth(duration: 0.22), value: value)
        }
    }
}
