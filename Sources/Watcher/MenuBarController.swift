import AppKit
import Observation
import SwiftUI
import WatcherCore

/// The menu bar item and the panel under it. `MenuBarExtra` can't be used because it draws its own
/// window frame and can't show the dark pill.
@MainActor
final class MenuBarController: NSObject, NSWindowDelegate {
    private let list: SessionList
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    private let panel = ListPanel()
    private var outsideClicks: Any?
    private let onOpen: () -> Void
    private var closedAt: TimeInterval = 0
    private var isOpen = false
    private var entrance = Entrance.done

    private enum Entrance { case waitingForSize, moving, done }
    /// How far above its resting place the panel starts.
    private static let drop: CGFloat = 8

    init(list: SessionList, onOpen: @escaping () -> Void) {
        self.list = list
        self.onOpen = onOpen
        super.init()
        panel.delegate = self
        panel.onCancel = { [weak self] in self?.close() }
        if let button = item.button {
            let pill = PassthroughHostingView(rootView: StatusPill(list: list) { [weak self] in self?.item.length = $0.width })
            pill.translatesAutoresizingMaskIntoConstraints = false
            button.addSubview(pill)
            NSLayoutConstraint.activate([
                pill.centerXAnchor.constraint(equalTo: button.centerXAnchor),
                pill.centerYAnchor.constraint(equalTo: button.centerYAnchor)
            ])
            button.target = self
            button.action = #selector(toggle)
        }
        trackSummary()
    }

    private func trackSummary() {
        withObservationTracking {
            item.button?.setAccessibilityLabel("Watcher, \(list.spokenSummary)")
        } onChange: { [weak self] in
            Task { @MainActor in self?.trackSummary() }
        }
    }

    @objc private func toggle() {
        if isOpen { return close() }
        // The click that closes the panel from outside can be the same one that lands here.
        guard ProcessInfo.processInfo.systemUptime - closedAt > 0.2 else { return }
        open()
    }

    private func open() {
        guard let screen = item.button?.window?.screen ?? NSScreen.main else { return }
        onOpen()
        let view = NSHostingView(rootView: ListView(
            list: list, maxHeight: screen.visibleFrame.height - 24,
            onResize: { [weak self] in self?.fit($0) },
            open: { [weak self] row in
                self?.close()
                SessionOpener.open(row)
            }
        ))
        view.sizingOptions = []
        isOpen = true
        entrance = .waitingForSize
        panel.alphaValue = 0
        panel.ignoresMouseEvents = false
        panel.contentView = view
        view.layoutSubtreeIfNeeded()
        panel.makeKeyAndOrderFront(nil)
        outsideClicks = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            MainActor.assumeIsolated { self?.close() }
        }
    }

    private func close() {
        guard isOpen else { return }
        isOpen = false
        entrance = .done
        closedAt = ProcessInfo.processInfo.systemUptime
        if let outsideClicks { NSEvent.removeMonitor(outsideClicks) }
        outsideClicks = nil
        panel.ignoresMouseEvents = true
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.04
            panel.animator().alphaValue = 0
        } completionHandler: { [weak self] in
            MainActor.assumeIsolated {
                // It may have been opened again while fading out.
                guard let self, !self.isOpen else { return }
                self.panel.orderOut(nil)
                self.panel.contentView = nil
            }
        }
    }

    /// Keeps the panel's top edge under the menu bar while the list changes height.
    private func fit(_ size: CGSize) {
        guard isOpen, let anchor = item.button?.window, let visible = (anchor.screen ?? .main)?.visibleFrame else { return }
        // A count change can resize the menu bar item while the panel is open.
        // Anchor once per opening and keep the panel still under the pointer.
        let preferredX = entrance == .waitingForSize ? anchor.frame.maxX - size.width : panel.frame.minX
        let x = min(max(preferredX, visible.minX + 8), visible.maxX - size.width - 8)
        let frame = NSRect(x: x, y: visible.maxY - 8 - size.height, width: size.width, height: size.height)
        switch entrance {
        case .waitingForSize:
            let still = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
            panel.setFrame(frame.offsetBy(dx: 0, dy: still ? 0 : Self.drop), display: true)
            panel.invalidateShadow()
            entrance = .moving
            move(to: frame)
        case .moving:
            move(to: frame)
        case .done:
            panel.setFrame(frame, display: false)
            panel.invalidateShadow()
        }
    }

    private func move(to frame: NSRect) {
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.09
            context.timingFunction = CAMediaTimingFunction(controlPoints: 0.2, 0.8, 0.3, 1)
            panel.animator().setFrame(frame, display: true)
            panel.animator().alphaValue = 1
        } completionHandler: { [weak self] in
            MainActor.assumeIsolated {
                guard let self, self.isOpen, self.panel.frame == frame else { return }
                self.entrance = .done
                self.panel.invalidateShadow()
            }
        }
    }

    func windowDidResignKey(_ notification: Notification) { close() }
}

private final class ListPanel: NSPanel {
    var onCancel: () -> Void = {}

    init() {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 340, height: 100),
                   styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        level = .popUpMenu
        animationBehavior = .none
        isReleasedWhenClosed = false
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        title = "Watcher"
    }

    override var canBecomeKey: Bool { true }
    override func cancelOperation(_ sender: Any?) { onCancel() }
}

/// Lets clicks through to the status bar button underneath.
private final class PassthroughHostingView<Content: View>: NSHostingView<Content> {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}
