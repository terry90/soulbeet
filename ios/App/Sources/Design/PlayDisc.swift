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
        /// The player does not have the songs yet.
        case starting

        var pauses: Bool { self == .pause || self == .loading }
        /// What a press does.
        var word: String { pauses ? "Pause" : "Play" }
    }

    let size: Size
    var sign = Sign.play
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let isSolid = size != .item || sign != .play
        let ink = isSolid ? Palette.greenInk : Color(rgb: 0xFFFBFF)
        PlaySymbol(isPlaying: sign.pauses, side: size.rawValue, isLoading: sign == .loading || sign == .starting)
            .foregroundStyle(ink).tint(ink)
            .frame(width: size.rawValue, height: size.rawValue)
            .background(isSolid ? Palette.greenSolid : Color(rgb: 0x0D091B, opacity: 0.7), in: .circle)
            .overlay { if !isSolid { Circle().strokeBorder(.white.opacity(0.32)) } }
            .transaction { $0.animation = nil }
            .opacity(isEnabled ? 1 : 0.4)
    }
}

extension ShownPlayer {
    var sign: PlayDisc.Sign { state == .loading ? .loading : isActive ? .pause : .play }
}

/// The rounded triangle balances around the same point as the two bars.
private struct PlaybackMark: Shape {
    let paused: Bool

    func path(in rect: CGRect) -> Path {
        var path = Path()
        if paused {
            for x in [4.6, 14.15] {
                path.addRoundedRect(in: CGRect(x: x, y: 3.2, width: 5.25, height: 17.6), cornerSize: CGSize(width: 1.7, height: 1.7))
            }
        } else {
            path.move(to: CGPoint(x: 6.43, y: 4.7))
            path.addQuadCurve(to: CGPoint(x: 8.43, y: 3.55), control: CGPoint(x: 6.43, y: 2.45))
            path.addLine(to: CGPoint(x: 21.03, y: 10.77))
            path.addQuadCurve(to: CGPoint(x: 21.03, y: 13.23), control: CGPoint(x: 23.08, y: 12))
            path.addLine(to: CGPoint(x: 8.43, y: 20.45))
            path.addQuadCurve(to: CGPoint(x: 6.43, y: 19.3), control: CGPoint(x: 6.43, y: 21.55))
            path.closeSubpath()
        }
        return path.applying(CGAffineTransform(scaleX: rect.width / 24, y: rect.height / 24))
    }
}

/// Change symbols immediately. A short wait for a song shouldn't flash a spinner.
struct PlaySymbol: View {
    let isPlaying: Bool
    /// Of the circle around it.
    let side: CGFloat
    var isLoading = false
    /// A preview stops instead.
    var active = "pause.fill"
    @State private var isSlow = false
    var body: some View {
        let mark = side * 17 / 32
        ZStack {
            if isLoading && isSlow {
                ProgressView()
            } else if isPlaying && active != "pause.fill" {
                Image(systemName: active).font(.system(size: side * 0.42, weight: .bold))
            } else {
                PlaybackMark(paused: isPlaying).fill()
            }
        }
        .frame(width: mark, height: mark)
        .accessibilityHidden(true)
        .task(id: isLoading) {
            isSlow = false
            guard isLoading, (try? await Task.sleep(for: .milliseconds(500))) != nil else { return }
            isSlow = true
        }
    }
}

/// The sign and the word on a `FilledButton` that plays.
struct PlayLabel: View {
    let word: String
    var isLoading = false
    @ScaledMetric(relativeTo: .body) private var side: CGFloat = 34

    var body: some View {
        HStack(spacing: 8) {
            PlaySymbol(isPlaying: false, side: side, isLoading: isLoading).tint(Palette.greenInk)
            Text(word)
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
