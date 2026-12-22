import AppKit
import CoreText
import SwiftUI

/// Values from the approved design, Paper artboard A3.7. The panel is dark in both appearances.
enum Theme {
    static let title = Color(hex: 0xFFFFFF)
    static let quietTitle = Color(hex: 0xB6B6BA)
    static let detail = Color(hex: 0xB0B0B4)
    static let source = Color(hex: 0x8A8F96)
    static let cardDetail = Color(hex: 0xCBD0D6)
    static let cardSource = Color(hex: 0xA9B0B8)
    static let label = Color(hex: 0xA0A0A4)
    static let rule = Color(hex: 0x262A30)
    static let edge = Color(hex: 0x303842)
    static let card = Color.white.opacity(0.05)
    static let rowHover = Color.white.opacity(0.075)
    static let lamp = Color(hex: 0xD0423C)
    static let lampGlow = Color(hex: 0xE25C52)
    static let confirmed = Color(hex: 0x91E6BE)
    /// Git prints the current branch in green. This is GitHub's green for dark backgrounds.
    static let branch = Color(hex: 0x3FB950)
    static let warning = Color(hex: 0xF5C675)
    static let bright = Color(hex: 0xF4F4F2)
    static let dim = Color(hex: 0xC4C4C8)

    static let panel = gradient((0, 0x171A1F), (1, 0x121519))
    static let pill = gradient((0, 0x262B31), (0.56, 0x1C2127), (1, 0x1F242A))

    static func gradient(_ stops: (CGFloat, UInt32)...) -> LinearGradient {
        LinearGradient(stops: stops.map { .init(color: Color(hex: $0.1), location: $0.0) },
                       startPoint: .top, endPoint: .bottom)
    }

    static func text(_ size: CGFloat) -> Font { font("Geist-Regular", size, .system(size: size)) }
    static func mono(_ size: CGFloat) -> Font { font("SpaceMono-Regular", size, .system(size: size, design: .monospaced)) }

    private static func font(_ name: String, _ size: CGFloat, _ fallback: Font) -> Font {
        _ = registerFonts
        return NSFont(name: name, size: size) == nil ? fallback : .custom(name, fixedSize: size)
    }

    private static let registerFonts: Void = {
        for name in ["Geist", "SpaceMono-Regular"] {
            if let url = Bundle.main.url(forResource: name, withExtension: "ttf", subdirectory: "Fonts") {
                CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
            }
        }
    }()
}

extension Color {
    init(hex: UInt32) {
        self.init(.sRGB, red: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255, blue: Double(hex & 255) / 255)
    }
}

struct CheckMark: Shape {
    func path(in rect: CGRect) -> Path {
        func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: rect.minX + x / 24 * rect.width, y: rect.minY + y / 24 * rect.height)
        }
        return Path { path in
            path.move(to: point(5, 12))
            path.addLine(to: point(9, 16))
            path.addLine(to: point(19, 6))
        }
    }
}

struct CheckIcon: View {
    let size: CGFloat
    let color: Color
    var weight: CGFloat = 1.9

    var body: some View {
        CheckMark()
            .stroke(color, style: StrokeStyle(lineWidth: weight * size / 24, lineCap: .round, lineJoin: .round))
            .frame(width: size, height: size)
    }
}

/// The git branch symbol used by GitHub and most code editors.
struct BranchIcon: View {
    let size: CGFloat
    let color: Color

    var body: some View {
        BranchMark()
            .stroke(color, style: StrokeStyle(lineWidth: 1.5 * size / 16, lineCap: .round, lineJoin: .round))
            .frame(width: size, height: size)
    }

    private struct BranchMark: Shape {
        func path(in rect: CGRect) -> Path {
            let unit = rect.width / 16
            func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
                CGPoint(x: rect.minX + x * unit, y: rect.minY + y * unit)
            }
            return Path { path in
                for center in [point(4.25, 3.25), point(11.75, 3.25), point(4.25, 12.75)] {
                    path.addEllipse(in: CGRect(x: center.x - 1.5 * unit, y: center.y - 1.5 * unit, width: 3 * unit, height: 3 * unit))
                }
                path.move(to: point(4.25, 4.75))
                path.addLine(to: point(4.25, 11.25))
                path.move(to: point(11.75, 4.75))
                path.addLine(to: point(11.75, 6))
                path.addQuadCurve(to: point(10, 7.75), control: point(11.75, 7.75))
                path.addLine(to: point(6, 7.75))
                path.addQuadCurve(to: point(4.25, 9.5), control: point(4.25, 7.75))
            }
        }
    }
}

struct RunningIcon: View {
    let size: CGFloat
    let color: Color
    let track: Color

    var body: some View {
        let line = 2.4 * size / 24
        ZStack {
            Circle().stroke(track, lineWidth: line)
            Circle().trim(from: 0, to: 0.25)
                .stroke(color, style: StrokeStyle(lineWidth: line, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: size * 0.75, height: size * 0.75)
        .frame(width: size, height: size)
    }
}

/// The running icon, turning once a second. Holds still with Reduce Motion on.
/// macOS runs the animation, so the app does no work per frame.
struct Spinner: View {
    let size: CGFloat
    let color: Color
    let track: Color
    var spinning = true
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if spinning && !reduceMotion {
            let line = 2.4 * size / 24
            Circle().stroke(track, lineWidth: line)
                .frame(width: size * 0.75, height: size * 0.75)
                .frame(width: size, height: size)
                .overlay { SpinningArc(color: NSColor(color), diameter: size * 0.75, line: line) }
        } else {
            RunningIcon(size: size, color: color, track: track)
        }
    }
}

private struct SpinningArc: NSViewRepresentable {
    let color: NSColor
    let diameter, line: CGFloat

    func makeNSView(context: Context) -> ArcView { ArcView(color: color, diameter: diameter, line: line) }
    func updateNSView(_ view: ArcView, context: Context) {}
}

private final class ArcView: NSView {
    private let arc = CAShapeLayer()

    init(color: NSColor, diameter: CGFloat, line: CGFloat) {
        super.init(frame: .zero)
        wantsLayer = true
        arc.path = CGPath(ellipseIn: CGRect(x: -diameter / 2, y: -diameter / 2, width: diameter, height: diameter), transform: nil)
        arc.strokeEnd = 0.25
        arc.fillColor = nil
        arc.strokeColor = color.cgColor
        arc.lineWidth = line
        arc.lineCap = .round
        layer?.addSublayer(arc)
    }

    required init?(coder: NSCoder) { nil }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        arc.position = CGPoint(x: bounds.midX, y: bounds.midY)
        arc.contentsScale = window?.backingScaleFactor ?? 2
        CATransaction.commit()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        arc.removeAllAnimations()
        guard window != nil else { return }
        let turn = CABasicAnimation(keyPath: "transform.rotation.z")
        turn.fromValue = 0
        turn.toValue = -2 * Double.pi
        turn.duration = 1
        turn.repeatCount = .infinity
        turn.isRemovedOnCompletion = false
        turn.preferredFrameRateRange = CAFrameRateRange(minimum: 24, maximum: 60, preferred: 30)
        arc.add(turn, forKey: "turn")
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// The small raised key from the "Done button states" artboard.
struct KeyStyle: ButtonStyle {
    var confirmed = false

    func makeBody(configuration: Configuration) -> some View {
        KeyFace(label: configuration.label, pressed: configuration.isPressed, confirmed: confirmed)
    }

    private struct KeyFace: View {
        let label: Configuration.Label
        let pressed: Bool
        let confirmed: Bool
        @State private var hovering = false

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: 6)
            label
                .font(Theme.text(11))
                .foregroundStyle(pressed ? Theme.cardDetail : hovering ? .white : Color(hex: 0xDBDBD9))
                .opacity(confirmed ? 0 : 1)
                .animation(.easeOut(duration: 0.035), value: confirmed)
                .padding(.horizontal, 8)
                .frame(height: 20)
                .overlay {
                    CheckMark().trim(from: 0, to: confirmed ? 1 : 0)
                        .stroke(Theme.confirmed, style: StrokeStyle(lineWidth: 1.7, lineCap: .round, lineJoin: .round))
                        .frame(width: 17, height: 17)
                        .animation(.easeOut(duration: 0.07).delay(0.02), value: confirmed)
                }
                .background {
                    shape.fill(fill)
                        .strokeBorder(Color(hex: pressed ? 0x2C343C : hovering ? 0x5F6871 : 0x343B44))
                        .shadow(color: .black.opacity(pressed ? 0 : 0.25), radius: 1, y: 1)
                    shape.fill(Color(hex: 0x203D34))
                        .strokeBorder(Theme.confirmed.opacity(0.32))
                        .opacity(confirmed ? 1 : 0)
                        .animation(.easeOut(duration: 0.06), value: confirmed)
                }
                .contentShape(shape)
                .onHover { hovering = $0 }
        }

        private var fill: LinearGradient {
            if pressed { return Theme.gradient((0, 0x0E1114), (1, 0x14171C)) }
            if hovering {
                return Theme.gradient((0, 0x444C56), (0.34, 0x39414B), (0.46, 0x2B323A), (0.78, 0x292F36), (1, 0x313840))
            }
            return Theme.gradient((0, 0x262B31), (0.35, 0x21272D), (0.56, 0x1C2127), (0.82, 0x1A1F25), (1, 0x1F242A))
        }
    }
}
