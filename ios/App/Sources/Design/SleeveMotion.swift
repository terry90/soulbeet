import SwiftUI

/// The illustration is always visible underneath. Only its highlights need a clock.
struct SleeveMotion: View {
    let name: String
    let active: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scene
    @State private var visible = false
    @State private var layers: [SleeveLayer] = []

    var body: some View {
        let running = active && visible && scene == .active && !reduceMotion
        ZStack {
            if running && !layers.isEmpty {
                TimelineView(.animation(minimumInterval: 1.0 / 30)) { tick in
                    Canvas { context, size in
                        // Match scaledToFill on the 600 by 400 illustration.
                        let scale = max(size.width / 600, size.height / 400)
                        context.translateBy(x: (size.width - 600 * scale) / 2, y: (size.height - 400 * scale) / 2)
                        context.scaleBy(x: scale, y: scale)
                        for layer in layers { layer.paint(context, at: tick.date.timeIntervalSinceReferenceDate) }
                    }
                }
                .transition(.opacity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .allowsHitTesting(false)
        .onScrollVisibilityChange(threshold: 0.01) { visible = $0 }
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.3), value: running && !layers.isEmpty)
        .task(id: running ? name : nil) {
            guard running, layers.isEmpty else { return }
            let loaded = await SleeveLayer.load(name)
            if !Task.isCancelled { layers = loaded }
        }
    }
}

struct SleeveLayer: Decodable, Sendable {
    enum Shape: String, Decodable { case glow, box, ellipse, arc }
    let shape: Shape
    let color: String
    let seconds: Double
    let offset, start, sweep, width: Double?
    let keys: [[Double]]

    static func load(_ name: String) async -> [Self] {
        guard let url = Bundle.main.url(forResource: name, withExtension: "json"),
              let data = try? Data(contentsOf: url) else { return [] }
        return (try? JSONDecoder().decode([Self].self, from: data)) ?? []
    }

    func paint(_ canvas: GraphicsContext, at time: Double) {
        let phase = (time / seconds + (offset ?? 0)).truncatingRemainder(dividingBy: 1)
        guard let i = keys.firstIndex(where: { $0[0] > phase }), i > 0 else { return }
        let a = keys[i - 1], b = keys[i]
        let t = (phase - a[0]) / (b[0] - a[0])
        func value(_ index: Int) -> Double { a[index] + t * (b[index] - a[index]) }

        let rx = value(3), ry = value(4), alpha = value(6)
        guard alpha > 0, rx > 0, ry > 0, let rgb = UInt32(color.dropFirst(), radix: 16) else { return }
        var context = canvas
        context.translateBy(x: value(1), y: value(2))
        context.rotate(by: .degrees(value(5)))
        context.opacity = alpha
        let ink = Color(rgb: rgb)
        let bounds = CGRect(x: -rx, y: -ry, width: 2 * rx, height: 2 * ry)
        switch shape {
        case .glow:
            context.scaleBy(x: rx, y: ry)
            let gradient = Gradient(colors: [ink, ink.opacity(0)])
            context.fill(Path(CGRect(x: -1, y: -1, width: 2, height: 2)),
                         with: .radialGradient(gradient, center: .zero, startRadius: 0, endRadius: 1))
        case .box: context.fill(Path(bounds), with: .color(ink))
        case .ellipse: context.fill(Path(ellipseIn: bounds), with: .color(ink))
        case .arc:
            guard let start, let sweep, let width else { return }
            var arc = Path()
            arc.addRelativeArc(center: .zero, radius: 1, startAngle: .degrees(start), delta: .degrees(sweep),
                               transform: CGAffineTransform(scaleX: rx, y: ry))
            context.stroke(arc, with: .color(ink), style: StrokeStyle(lineWidth: width, lineCap: .round))
        }
    }
}
