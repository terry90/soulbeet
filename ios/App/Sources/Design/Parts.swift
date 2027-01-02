import SwiftUI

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
    /// Switched off, a button that plays only fades, like the round ones.
    var plays = false
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        let isGreen = isEnabled || plays
        return configuration.label
            .role(.body, weight: .semibold)
            .foregroundStyle(isGreen ? Palette.greenInk : Palette.textMuted)
            .multilineTextAlignment(.center)
            .padding(.horizontal, 20).padding(.vertical, 12)
            .frame(minHeight: 48)
            // Round enough to stand in a list, which cuts the corners of its rows.
            .background(isGreen ? Palette.greenSolid : Palette.surfaceHigh, in: .capsule)
            .opacity(isGreen && !isEnabled ? 0.4 : configuration.isPressed ? 0.8 : 1)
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
