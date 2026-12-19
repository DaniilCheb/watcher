import SwiftUI

/// One still of the completed row, sampled once. No particle work on idle rows.
struct DoneDissolve {
    static let checkTime = Duration.milliseconds(90)
    static let duration = 0.40

    private struct Speck {
        let x, y, start, drift, lift, radius, life, brightness: Double
        let mint: Bool
    }

    // Break the ink along the same uneven edge that releases the particles.
    private static func ripple(_ y: Double) -> Double {
        0.023 * sin(11 * y) + 0.015 * sin(29 * y) + 0.009 * sin(67 * y)
    }

    private let image: Image
    private let specks: [Speck]
    let start: Date

    @MainActor init?(content: some View, size: CGSize, scale: CGFloat) {
        guard size.width > 0, size.height > 0 else { return nil }
        let renderer = ImageRenderer(content: content.environment(\.displayScale, scale))
        renderer.proposedSize = ProposedViewSize(size)
        renderer.scale = scale
        guard let bitmap = renderer.cgImage else { return nil }
        image = Image(decorative: bitmap, scale: scale)

        // Downsample to roughly one sample per 2pt square. Skip transparent
        // pixels and the dark fill of the key, keeping the lettering and tick.
        let w = Int(ceil(size.width / 2)), h = Int(ceil(size.height / 2))
        guard let pixels = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8,
                                     bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                                     bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
              let data = pixels.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        pixels.interpolationQuality = .high
        pixels.draw(bitmap, in: CGRect(x: 0, y: 0, width: w, height: h))
        var points: [Speck] = []
        var seed: UInt32 = 17
        func random() -> Double {
            seed = seed &* 1664525 &+ 1013904223
            return Double(seed) / Double(UInt32.max)
        }
        for i in 0..<(w * h) where data[4 * i + 1] > 44 {
            let x = (Double(i % w) + random()) / Double(w)
            let y = (Double(i / w) + random()) / Double(h)
            let key = x > 0.85
            let cluster = sin(x * 51 + y * 4) * cos(y * 14 - x * 7)
            let weight = pow(random(), 3)
            let start = 0.39 * x + 0.08 * random() + (key ? 0.19 : Self.ripple(y))
            points.append(Speck(x: x, y: y, start: max(0, start),
                                drift: -22 + random() * 100 + 22 * cluster,
                                lift: random() * 53 - 29 + 10 * cluster,
                                radius: 0.42 + weight * 1.36,
                                life: 0.63 + 0.23 * random() + 0.14 * weight,
                                brightness: 0.54 + 0.27 * random() + 0.19 * weight,
                                mint: key || random() < 0.32))
        }
        specks = points
        start = .now
    }

    func frame(at progress: Double) -> some View {
        Canvas { context, bounds in
            // Let the trail spill into the row spacing without clipping its tips.
            let size = CGSize(width: bounds.width - 32, height: bounds.height - 32)
            context.translateBy(x: 16, y: 16)
            let rect = CGRect(origin: .zero, size: size)
            // Sweep across the type first. Keep the key intact until the dust arrives.
            var ink = context
            var remaining = Path()
            remaining.move(to: CGPoint(x: size.width, y: 0))
            for line in 0...Int(ceil(size.height)) {
                let y = Double(line)
                let edge = (progress - 0.05 - Self.ripple(y / size.height)) / 0.39
                remaining.addLine(to: CGPoint(x: min(0.85, max(0, edge)) * size.width, y: y))
            }
            remaining.addLine(to: CGPoint(x: size.width, y: size.height))
            remaining.closeSubpath()
            ink.clip(to: remaining)
            ink.opacity = max(0, min(1, (0.66 - progress) / 0.13))
            ink.draw(image, in: rect)

            let target = CGPoint(x: size.width - 22, y: size.height - 10)
            for p in specks {
                let t = (progress - p.start) / ((1 - p.start) * p.life)
                guard t > 0, t < 1 else { continue }
                let origin = CGPoint(x: p.x * size.width, y: p.y * size.height)
                // Ease each flight independently so late flecks still get a soft landing.
                let travel = t * t * (3 - 2 * t)
                let arc = sin(travel * .pi)
                let pull = travel * travel
                let isKey = p.x > 0.85
                let x = origin.x + (isKey ? (p.drift - 50) * travel * 0.65 : p.drift * arc + (target.x - origin.x) * pull)
                let bend = (0.46 - p.y) * size.height * 0.48 + 6 * sin(x * 0.035)
                let y = origin.y + (p.lift + bend) * arc + (target.y - origin.y) * pull
                let r = p.radius * (1 - 0.53 * t)
                let dot = CGRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r)
                let clearance = min(x, size.width - x, y, size.height - y)
                let feather = max(0, min(1, (clearance + 14) / 12))
                context.opacity = p.brightness * min(1, t * 10) * (1 - travel * travel) * feather
                context.fill(Path(ellipseIn: dot), with: .color(p.mint ? Theme.confirmed : Theme.bright))
            }
        }
        .padding(-16)
    }
}
