import AppKit
import SwiftUI
import WatcherCore

struct ListView: View {
    let list: SessionList
    var maxHeight: CGFloat = 800
    var onResize: (CGSize) -> Void = { _ in }
    var open: (Row) -> Void = { _ in }
    @State private var contentHeight: CGFloat = 0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage(CompletionSound.preference) private var playCompletionSound = true
    @State private var reviewCount = 12
    @State private var finishing: [Row] = []

    private static let footerHeight: CGFloat = 34

    private var arrival: Animation? {
        reduceMotion ? nil : .timingCurve(0.28, 0, 0.18, 1, duration: 0.30)
    }

    private var runningTransition: AnyTransition {
        guard !reduceMotion else { return .identity }
        let appear = AnyTransition.modifier(
            active: ArrivalEffect(visible: false), identity: ArrivalEffect(visible: true)
        )
        return .asymmetric(insertion: appear.animation(.easeOut(duration: 0.26).delay(0.08)),
                           removal: .opacity.animation(.easeOut(duration: 0.10)))
    }

    private var reflow: Animation? {
        reduceMotion ? nil : .timingCurve(0.28, 0, 0.18, 1, duration: 0.16)
    }

    // Keep scroll position independent of SwiftUI's automatic size compensation.
    private func changeRows(_ changes: () -> Void) {
        var transaction = Transaction(animation: reflow)
        transaction.scrollContentOffsetAdjustmentBehavior = .disabled
        withTransaction(transaction, changes)
    }

    private func markDone(_ row: Row) {
        let before = list.model
        guard before.ready.contains(row) || before.needsYou.contains(row) else { return }
        changeRows {
            list.markDone(row)
            if !reduceMotion { finishing.append(row) }
        }
    }

    private func undo() {
        changeRows {
            finishing.removeAll { $0.id == list.undoable?.id }
            list.undoDone()
        }
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 15)
        VStack(spacing: 0) {
            ScrollView {
                groups.onGeometryChange(for: CGFloat.self, of: { $0.size.height }) { height in
                    var resize = Transaction(animation: contentHeight == 0 ? nil : reflow)
                    resize.scrollContentOffsetAdjustmentBehavior = .disabled
                    withTransaction(resize) { contentHeight = height }
                }
            }
            .defaultScrollAnchor(.top, for: .alignment)
            .scrollBounceBehavior(.basedOnSize)
            // A permanent scroll bar would push the rows out of line, so a fade shows there is more.
            .scrollIndicators(.never)
            .modifier(ViewportHeight(height: min(contentHeight, maxHeight - Self.footerHeight)))
            .mask {
                VStack(spacing: 0) {
                    Color.black
                    LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom)
                        .frame(height: contentHeight > maxHeight - Self.footerHeight ? 28 : 0)
                }
            }
            footer
        }
        .padding(.horizontal, 6)
        .frame(width: 340)
        .background(Theme.panel, in: shape)
        .clipShape(shape)
        .overlay { shape.strokeBorder(Theme.edge).allowsHitTesting(false) }
        .fixedSize()
        .onGeometryChange(for: CGSize.self, of: \.size) { size in
            if size.height > Self.footerHeight + 1 { onResize(size) }
        }
        // The hosting window can trail a resize by a frame. Keep the top fixed.
        .frame(minHeight: 0, maxHeight: .infinity, alignment: .top)
        .environment(\.colorScheme, .dark)
        .onChange(of: list.model) { _, live in
            guard !finishing.isEmpty else { return }
            let ids = Set((live.needsYou + live.ready + live.running).map(\.id))
            finishing.removeAll { ids.contains($0.id) }
        }
    }

    private var groups: some View {
        // Ages are in whole minutes, so refreshing twice a minute keeps them right.
        TimelineView(.periodic(from: .now, by: 30)) { context in
            let model = list.displayedModel(finishing: finishing)
            VStack(spacing: 0) {
                if list.usage.codex != nil || list.usage.claude != nil {
                    UsageView(usage: list.usage)
                        .padding(.top, 14)
                        .padding(.bottom, 14)
                        .overlay(alignment: .bottom) { Rule() }
                }
                if !list.notices.isEmpty {
                    let tint = list.hasWarning ? Theme.warning : Theme.dim
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Image(systemName: list.hasWarning ? "exclamationmark.triangle.fill" : "info.circle")
                            .foregroundStyle(tint)
                            .accessibilityHidden(true)
                        Text(list.notices.map(\.message).joined(separator: "\n"))
                            .foregroundStyle(Theme.title)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(Theme.text(12))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(11)
                    .background(tint.opacity(0.08), in: RoundedRectangle(cornerRadius: 9))
                    .padding(.vertical, 6)
                } else if model.isEmpty {
                    Text("Nothing needs you")
                        .font(Theme.text(12))
                        .foregroundStyle(Theme.detail)
                        .frame(height: 76)
                }
                if !model.needsYou.isEmpty {
                    VStack(spacing: 8) {
                        GroupLabel("Needs you") {
                            Circle().fill(Theme.lamp).frame(width: 8, height: 8)
                                .shadow(color: Theme.lampGlow.opacity(0.8), radius: 4)
                        }
                        ForEach(model.needsYou) { row in
                            actionableRow(row, now: context.date, style: .card)
                        }
                    }
                    .padding(.top, 14)
                    .padding(.bottom, model.ready.isEmpty ? 14 : 0)
                }
                if !model.ready.isEmpty {
                    VStack(spacing: 10) {
                        GroupLabel("Ready for review") { CheckIcon(size: 14, color: Theme.quietTitle) }
                        VStack(spacing: 16) {
                            ForEach(model.ready.prefix(reviewCount)) { row in
                                actionableRow(row, now: context.date, style: .plain)
                            }
                            if model.ready.count > reviewCount {
                                Button("Show earlier reviews (\(model.ready.count - reviewCount) left)") {
                                    reviewCount += 24
                                }
                                .buttonStyle(FooterStyle())
                                .font(Theme.text(12))
                            }
                        }
                    }
                    .padding(.top, model.needsYou.isEmpty ? 14 : 15)
                    .padding(.bottom, 15)
                }
                if !model.running.isEmpty {
                    let isFirst = model.needsYou.isEmpty && model.ready.isEmpty
                    VStack(spacing: 10) {
                        GroupLabel("Running") {
                            Spinner(size: 12, color: Theme.quietTitle, track: Color(hex: 0x3C444F),
                                    spinning: model.runningCount > 0)
                        }
                        VStack(spacing: 12) {
                            ForEach(model.running) { row in
                                RowView(row: row, now: context.date, style: .quiet, open: open, markDone: list.markDone)
                                    .transition(runningTransition)
                            }
                        }
                    }
                    .padding(.top, isFirst ? 14 : 13)
                    .padding(.bottom, 14)
                    .overlay(alignment: .top) { if !isFirst { Rule() } }
                    .transition(runningTransition)
                }
            }
            .animation(arrival, value: model.running.map(\.id))
        }
    }

    private func actionableRow(_ row: Row, now: Date, style: RowView.Style) -> some View {
        let confirmed = finishing.contains(row)
        return RowView(row: row, now: now, style: style, open: open, markDone: markDone, confirmed: confirmed)
            .allowsHitTesting(!confirmed)
            .accessibilityHidden(confirmed)
            .task(id: confirmed) {
                guard confirmed else { return }
                // Start closing the gap as the last few specks fade.
                let hold = DoneDissolve.checkTime + .seconds(DoneDissolve.duration * 0.9)
                do { try await Task.sleep(for: hold) } catch { return }
                changeRows { finishing.removeAll { $0.id == row.id } }
            }
            .transition(reduceMotion ? .identity : .asymmetric(
                insertion: .opacity.animation(.easeOut(duration: 0.10).delay(0.06)),
                removal: .opacity.animation(.easeOut(duration: 0.06))
            ))
    }

    private var footer: some View {
        HStack(spacing: 0) {
            if list.undoable != nil {
                HStack(spacing: 0) {
                    CheckIcon(size: 14, color: Theme.confirmed, weight: 2.4).padding(.trailing, 5)
                    Text("Marked done · ").foregroundStyle(Theme.label)
                    Button("Undo", action: undo)
                        .buttonStyle(FooterStyle())
                        .accessibilityLabel("Undo marking done")
                }
                .transition(.opacity)
            }
            Spacer()
            Menu {
                Toggle("Play Sound on Completion", isOn: $playCompletionSound)
                Button("Preview Completion Sound") { CompletionSound.play() }
                Divider()
                Button("Show Done Sessions Again") {
                    finishing.removeAll()
                    list.showDoneAgain()
                }
                Divider()
                Button("Quit Watcher") { NSApp.terminate(nil) }
            } label: {
                Text("Settings")
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .buttonStyle(FooterStyle())
            .fixedSize()
        }
        .font(Theme.text(11))
        .padding(.horizontal, 11)
        .frame(height: Self.footerHeight)
        .overlay(alignment: .top) { Rule() }
    }
}

// Expose each intermediate height to the window instead of reporting only
// the final height while SwiftUI is still animating the list.
private struct ViewportHeight: ViewModifier, Animatable {
    var height: CGFloat
    nonisolated var animatableData: CGFloat {
        get { height }
        set { height = newValue }
    }

    func body(content: Content) -> some View {
        content.frame(height: height.rounded(), alignment: .top)
    }
}

private struct ArrivalEffect: ViewModifier {
    let visible: Bool

    func body(content: Content) -> some View {
        content
            .opacity(visible ? 1 : 0)
            .blur(radius: visible ? 0 : 2.3)
            .offset(y: visible ? 0 : -5)
    }
}

struct Rule: View {
    var body: some View { Theme.rule.frame(height: 1) }
}

private struct FooterStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        FooterLabel(label: configuration.label, pressed: configuration.isPressed)
    }

    private struct FooterLabel: View {
        let label: Configuration.Label
        let pressed: Bool
        @State private var hovering = false

        var body: some View {
            label
                .foregroundStyle(hovering && !pressed ? .white : Theme.quietTitle)
                .frame(height: 28)
                .contentShape(Rectangle())
                .onHover { hovering = $0 }
        }
    }
}

struct GroupLabel<Icon: View>: View {
    let title: String
    let icon: Icon

    init(_ title: String, @ViewBuilder icon: () -> Icon) {
        self.title = title
        self.icon = icon()
    }

    var body: some View {
        HStack(spacing: 7) {
            icon.frame(width: 12, height: 15).accessibilityHidden(true)
            Text(title)
                .font(Theme.text(11))
                .foregroundStyle(Theme.label)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
        }
        .frame(height: 15)
        .padding(.horizontal, 11)
    }
}

private struct RowView: View {
    enum Style { case card, plain, quiet }

    let row: Row
    let now: Date
    let style: Style
    let open: (Row) -> Void
    let markDone: (Row) -> Void
    var confirmed = false
    @State private var hovering = false
    @State private var dissolve: DoneDissolve?
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        foreground
            .opacity(confirmed && dissolve != nil ? 0 : 1)
            .overlay {
                if confirmed {
                    GeometryReader { proxy in
                        if let dissolve {
                            TimelineView(.animation) { clock in
                                let elapsed = clock.date.timeIntervalSince(dissolve.start)
                                dissolve.frame(at: elapsed / DoneDissolve.duration)
                            }
                        } else {
                            Color.clear.task {
                                do { try await Task.sleep(for: DoneDissolve.checkTime) } catch { return }
                                dissolve = DoneDissolve(content: foreground, size: proxy.size, scale: displayScale)
                            }
                        }
                    }
                    .allowsHitTesting(false)
                }
            }
            .onChange(of: confirmed) { if !confirmed { dissolve = nil } }
            .padding(.horizontal, 11)
            .padding(.top, style == .card ? 10 : 0)
            .padding(.bottom, style == .card ? 11 : 0)
            .background { rowButton }
            .onHover { hovering = $0 }
    }

    private var foreground: some View {
        HStack(alignment: .top, spacing: 16) {
            VStack(alignment: .leading, spacing: 0) {
                line(row.title, size: 13, height: 17, style == .quiet ? Theme.quietTitle : Theme.title)
                if let detail = row.detail {
                    line(detail, size: 12, height: 15, style == .card ? Theme.cardDetail : style == .quiet ? Theme.label : Theme.detail)
                        .padding(.top, 1)
                }
                sourceLine
                    .padding(.top, row.detail == nil ? 1 : 4)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            // The button behind the row speaks for this text and takes its clicks.
            .allowsHitTesting(false)
            .accessibilityHidden(true)

            VStack(alignment: .trailing, spacing: 0) {
                Text(shortDuration(now.timeIntervalSince(row.since)))
                    .font(Theme.mono(10))
                    .foregroundStyle(style == .card ? Theme.title : Theme.label)
                    .frame(height: 17)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                if row.canBeDone {
                    Spacer(minLength: 0)
                    Button("Done") { markDone(row) }
                        .buttonStyle(KeyStyle(confirmed: confirmed))
                        .accessibilityLabel("Mark \(row.title) done")
                }
            }
            .fixedSize(horizontal: true, vertical: false)
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var sourceLine: some View {
        let color = style == .card ? Theme.cardSource : Theme.source
        return HStack(spacing: 8) {
            line(row.source, size: 11, height: 14, color).layoutPriority(1)
            if let branch = row.branch {
                HStack(spacing: 3) {
                    BranchIcon(size: 11, color: Theme.branch)
                    // Branches often share a prefix, so keep both ends.
                    Text(branch).font(Theme.text(11)).lineLimit(1).truncationMode(.middle)
                }
                .foregroundStyle(color)
                .frame(height: 14)
            }
        }
    }

    private var rowButton: some View {
        Button { open(row) } label: {
            RoundedRectangle(cornerRadius: 9)
                .fill(hovering ? Theme.rowHover : style == .card ? Theme.card : .clear)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help([row.title, row.detail, row.branch.map { "Branch: \($0)" }].compactMap(\.self).joined(separator: "\n"))
        .accessibilityLabel([row.title, row.detail, row.source, row.branch.map { "branch \($0)" }].compactMap(\.self).joined(separator: ", "))
        .accessibilityHint(row.link == nil ? "Opens \(row.id.app.name)" : "Opens this session in \(row.id.app.name)")
        // Fills half the gap to the next row, so there is no dead space between them.
        .padding(.vertical, style == .card ? 0 : style == .plain ? -8 : -6)
    }

    private func line(_ text: String, size: CGFloat, height: CGFloat, _ color: Color) -> some View {
        Text(text)
            .font(Theme.text(size))
            .foregroundStyle(color)
            .lineLimit(1)
            .truncationMode(.tail)
            .frame(height: height)
    }
}
