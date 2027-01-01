import SwiftUI

/// The round button that starts and stops music, the same on every page.
struct PlayDisc: View {
    enum Size: CGFloat {
        /// Every song, album, mix and tile while browsing.
        case item = 32
        case mini = 34
        case member = 52
        case page = 56
        case player = 64
    }

    enum Sign {
        case play, pause, loading

        /// What a press does.
        var word: String { self == .play ? "Play" : "Pause" }
    }

    let size: Size
    var sign = Sign.play
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let isSolid = size != .item || sign != .play
        let ink = isSolid ? Palette.greenInk : Palette.green
        PlaySymbol(isPlaying: sign != .play, side: size.rawValue, isLoading: sign == .loading)
            .foregroundStyle(ink).tint(ink)
            .frame(width: size.rawValue, height: size.rawValue)
            .background(isSolid ? Palette.greenSolid : Palette.greenSurface, in: .circle)
            // Keep the triangle legible even over a light cover.
            .background(Palette.canvas, in: .circle)
            .opacity(isEnabled ? 1 : 0.4)
    }
}

extension ShownPlayer {
    var sign: PlayDisc.Sign { state == .loading ? .loading : isActive ? .pause : .play }
}

/// Play and pause turn into each other. Loading shows only when it takes a while,
/// because the player loads for a moment each time it goes on.
struct PlaySymbol: View {
    let isPlaying: Bool
    /// Of the circle around it.
    let side: CGFloat
    var isLoading = false
    /// A preview stops instead.
    var active = "pause.fill"
    @State private var isSlow = false
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    /// One goes before the other comes, so that they never lie on each other.
    private let leaving = Animation.easeOut(duration: 0.12)
    private let coming = Animation.easeIn(duration: 0.12).delay(0.14)

    var body: some View {
        let showsLoading = isLoading && isSlow
        Image(systemName: isPlaying ? active : "play.fill")
            .font(.system(size: side * 0.42, weight: .bold))
            .contentTransition(reducesMotion ? .opacity : .symbolEffect(.replace))
            // A triangle looks off when it stands in the exact middle.
            .offset(x: isPlaying ? 0 : side * 0.03)
            .opacity(showsLoading ? 0 : 1)
            .animation(showsLoading ? leaving : coming, value: showsLoading)
            .overlay {
                if showsLoading {
                    ProgressView()
                        .transition(.asymmetric(insertion: .opacity.animation(coming), removal: .opacity.animation(leaving)))
                }
            }
            .animation(.snappy(duration: 0.25), value: isPlaying)
            .animation(coming, value: showsLoading)
            .task(id: isLoading) {
                isSlow = false
                guard isLoading, (try? await Task.sleep(for: .milliseconds(500))) != nil else { return }
                isSlow = true
            }
    }
}

/// Downloads and plays: a cloud with a small triangle. One picture, because a menu shows nothing else.
struct CloudPlay: View {
    static let forMenu = picture(size: 16)
    private static let forRow = picture(size: 22)

    var body: some View { Image(uiImage: Self.forRow).foregroundStyle(Palette.green) }

    private static func picture(size: CGFloat) -> UIImage {
        func symbol(_ name: String, _ size: CGFloat, _ weight: UIImage.SymbolWeight) -> UIImage {
            let image = UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: weight))
            return image?.withTintColor(.black, renderingMode: .alwaysOriginal) ?? UIImage()
        }
        let cloud = symbol("cloud", size, .medium)
        let play = symbol("play.fill", size * 0.38, .bold)
        return UIGraphicsImageRenderer(size: cloud.size).image { _ in
            cloud.draw(at: .zero)
            // Most of the cloud is below the middle of its picture.
            play.draw(
                at: CGPoint(
                    x: (cloud.size.width - play.size.width) / 2 + size * 0.03, y: (cloud.size.height - play.size.height) / 2 + size * 0.06))
        }.withRenderingMode(.alwaysTemplate)
    }
}
