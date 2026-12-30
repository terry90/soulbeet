import SwiftUI

func scrubTarget(at x: Double, width: Double, length: Double) -> Double {
    width > 0 ? min(max(x / width, 0), 1) * length : 0
}

/// Not a `Slider`: on iOS 27 that does not report when the finger lets go.
struct ProgressBar<Middle: View>: View {
    enum Style {
        /// In Now Playing, with the times below.
        case page
        /// A thin line in the panel at the bottom.
        case panel
    }

    let style: Style
    /// Between the two times.
    let middle: Middle
    @Environment(AppServices.self) private var services
    /// Where the finger is. The music moves when it lets go. Resets itself, even if iOS cancels the touch.
    @GestureState private var dragged: Double?

    var body: some View {
        let player = services.shown
        let length = max(player.duration, 1)
        let shown = min(dragged ?? player.position, length)
        VStack(spacing: 0) {
            GeometryReader { space in
                let width = space.size.width
                ZStack(alignment: .leading) {
                    Capsule().fill(Palette.text.opacity(0.16))
                    Capsule().fill(Palette.green).frame(width: width * shown / length)
                }
                .frame(height: lineHeight)
                .frame(maxHeight: .infinity)
                .overlay(alignment: .topLeading) {
                    if style == .panel, dragged != nil { bubble(shown, at: width * shown / length, of: width) }
                }
                .contentShape(.rect)
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .updating($dragged) { touch, dragged, _ in
                            dragged = scrubTarget(at: touch.location.x, width: width, length: length)
                        }
                        .onEnded { player.seek(to: scrubTarget(at: $0.location.x, width: width, length: length)) }
                )
                .animation(.snappy(duration: 0.2), value: dragged == nil)
            }
            .frame(height: style == .page ? 44 : 28)
            .accessibilityElement()
            .accessibilityLabel("Position")
            .accessibilityValue("\(spokenTime(Int64(shown))) of \(spokenTime(Int64(length)))")
            .accessibilityAdjustableAction { direction in
                switch direction {
                case .increment: player.seek(to: player.position + 10)
                case .decrement: player.seek(to: player.position - 10)
                @unknown default: break
                }
            }
            // The finger has more room than the line takes.
            .padding(.top, style == .page ? 0 : -4).padding(.bottom, style == .page ? 0 : -2)
            if style == .page {
                let times = [playingTime(Int64(shown)), playingTime(Int64(player.duration))]
                ViewThatFits(in: .horizontal) {
                    // The times weigh the same, so that the middle does not move with them.
                    HStack(spacing: 8) {
                        time(times[0], widest: times[1], .leading)
                        Spacer(minLength: 0)
                        middle
                        Spacer(minLength: 0)
                        time(times[1], widest: times[1], .trailing)
                    }
                    VStack(spacing: 4) {
                        HStack {
                            Text(times[0])
                            Spacer()
                            Text(times[1])
                        }
                        .accessibilityHidden(true)
                        middle
                    }
                }
                .lineLimit(1)
                .role(.mono).foregroundStyle(Palette.textOnTint)
            }
        }
    }

    private func time(_ text: String, widest: String, _ alignment: Alignment) -> some View {
        Text(widest).hidden().overlay(alignment: alignment) { Text(text).fixedSize() }.accessibilityHidden(true)
    }

    private var lineHeight: CGFloat {
        switch style {
        case .page: dragged == nil ? 6 : 12
        case .panel: dragged == nil ? 3 : 7
        }
    }

    /// The panel has no room for the times, so they show while a finger is on the line.
    private func bubble(_ seconds: Double, at x: CGFloat, of width: CGFloat) -> some View {
        Text(playingTime(Int64(seconds))).role(.mono).foregroundStyle(Palette.text)
            .padding(.horizontal, 10).padding(.vertical, 6)
            .background(Palette.surfaceHighest, in: .capsule)
            .fixedSize()
            .frame(width: 80)
            .offset(x: min(max(x - 40, 0), max(width - 80, 0)), y: -40)
    }
}

extension ProgressBar {
    /// In Now Playing.
    init(@ViewBuilder middle: () -> Middle) {
        style = .page
        self.middle = middle()
    }
}

extension ProgressBar where Middle == EmptyView {
    /// In the panel at the bottom.
    init() {
        style = .panel
        middle = EmptyView()
    }
}
