import SwiftUI

/// The green button that starts music.
struct PlayCircle: View {
    var isPlaying = false
    var size: CGFloat = 44
    var isLoading = false

    var body: some View {
        // A triangle looks off when it stands in the exact middle.
        PlaySymbol(isPlaying: isPlaying, isLoading: isLoading, shift: size * 0.03)
            .font(.system(size: size * 0.42, weight: .bold))
            .foregroundStyle(Palette.greenInk).tint(Palette.greenInk)
            .frame(width: size, height: size)
            .background(Palette.greenSolid, in: .circle)
    }
}

/// Play and pause turn into each other. Loading shows only when it takes a while,
/// because the player loads for a moment each time it goes on.
struct PlaySymbol: View {
    let isPlaying: Bool
    var isLoading = false
    /// How far the triangle stands to the right.
    var shift: CGFloat = 0
    @State private var isSlow = false
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    /// One goes before the other comes, so that they never lie on each other.
    private let leaving = Animation.easeOut(duration: 0.12)
    private let coming = Animation.easeIn(duration: 0.12).delay(0.14)

    var body: some View {
        let showsLoading = isLoading && isSlow
        Image(systemName: isPlaying ? "pause.fill" : "play.fill")
            .contentTransition(reducesMotion ? .opacity : .symbolEffect(.replace))
            .offset(x: isPlaying ? 0 : shift)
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

/// A part of a circle, from the top.
struct Arc: View {
    let part: Double
    let width: CGFloat

    var body: some View {
        Circle().trim(from: 0, to: part).stroke(.tint, style: .init(lineWidth: width, lineCap: .round)).rotationEffect(.degrees(-90))
    }
}

/// A short word in capitals, such as the kind of a mix.
struct Tag: View {
    let text: String
    var color = Palette.pink
    var fill = Palette.pinkSurface

    var body: some View {
        Text(text)
            .role(.monoSmall)
            .foregroundStyle(color)
            .lineLimit(1)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(fill, in: .rect(cornerRadius: Corner.xs))
    }
}

/// The title of a part of a page.
struct Heading: View {
    let title: String
    init(_ title: String) { self.title = title }

    var body: some View {
        Text(title).role(.title).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
    }
}

/// The main button of a page.
struct FilledButton: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .role(.body, weight: .semibold)
            .foregroundStyle(isEnabled ? Palette.greenInk : Palette.textMuted)
            .multilineTextAlignment(.center)
            .padding(.horizontal, 20).padding(.vertical, 12)
            .frame(minHeight: 48)
            // Round enough to stand in a list, which cuts the corners of its rows.
            .background(isEnabled ? Palette.greenSolid : Palette.surfaceHigh, in: .capsule)
            .opacity(configuration.isPressed ? 0.8 : 1)
            .contentShape(.rect)
    }
}

/// Beside or below a `FilledButton`, for the other way.
struct OutlinedButton: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .role(.body, weight: .semibold)
            .foregroundStyle(isEnabled ? Palette.text : Palette.textMuted)
            .multilineTextAlignment(.center)
            .padding(.horizontal, 20).padding(.vertical, 12)
            .frame(minHeight: 48)
            .overlay { Capsule().strokeBorder(Palette.borderStrong) }
            .opacity(configuration.isPressed ? 0.8 : 1)
            .contentShape(.rect)
    }
}

extension View {
    func card(_ fill: Color = Palette.surface, corner: CGFloat = Corner.md) -> some View {
        background(fill, in: .rect(cornerRadius: corner))
            .overlay { RoundedRectangle(cornerRadius: corner).strokeBorder(Palette.border) }
    }

    /// The background behind a page and its lists, and how its text looks unless it says otherwise.
    func page() -> some View {
        role(.body).foregroundStyle(Palette.text).scrollContentBackground(.hidden).background(Palette.canvas)
    }
}
