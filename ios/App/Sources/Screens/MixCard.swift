import SoulbeetCore
import SwiftUI

/// A mix in its own colors. The round button plays it, the rest opens it.
struct MixCard: View {
    enum Shape {
        /// From edge to edge.
        case strip
        /// For a row that scrolls sideways.
        case wide, small
    }

    let mix: FfiPlaylist
    var shape = Shape.wide
    @Environment(AppServices.self) private var services
    @Environment(\.dynamicTypeSize) private var textSize
    @ScaledMetric(relativeTo: .headline) private var scale: CGFloat = 1

    var body: some View {
        let style = mixStyle(mix.slug ?? "")
        let corner = RoundedRectangle(cornerRadius: Corner.lg)
        let art = MixIllustration(slug: mix.slug, active: services.sign(of: mix) == .pause, caption: shape == .strip ? .leading : .bottom)
        NavigationLink(value: Route.playlist(id: mix.id, name: mix.name)) {
            content(style, hasCover: art == nil && mix.coverArtId != nil && !textSize.isAccessibilitySize)
                .multilineTextAlignment(.leading)
                .padding(14)
                .frame(width: width, alignment: .leading)
                .frame(maxWidth: shape == .strip ? .infinity : nil, maxHeight: shape == .strip ? nil : .infinity, alignment: .leading)
                .background {
                    if let art { art.clipShape(corner) }
                }
                .background(style.gradient, in: corner)
                .overlay { corner.strokeBorder(style.border) }
                .contentShape(corner)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilitySortPriority(1)
        // The smaller disc stands in a larger place to press.
        .overlay(alignment: shape == .strip ? .trailing : .bottomTrailing) { playButton.padding(isSeasonal(mix) ? 14 : 10) }
        // The name comes before its button.
        .accessibilityElement(children: .contain)
    }

    private var width: CGFloat? {
        switch shape {
        case .strip: nil
        case .wide: min(250 * scale, 330)
        case .small: min(164 * scale, 330)
        }
    }

    @ViewBuilder private func content(_ style: MixStyle, hasCover: Bool) -> some View {
        switch shape {
        case .strip:
            HStack(spacing: 12) {
                if hasCover { CoverView(id: mix.coverArtId, side: 60) }
                words(style)
                Spacer(minLength: 52)
            }
        case .wide, .small:
            VStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .top) {
                    tag(style)
                    Spacer(minLength: 4)
                    if hasCover { CoverView(id: mix.coverArtId, side: shape == .wide ? 60 : 48) }
                }
                .frame(minHeight: shape == .wide ? 60 : 48, alignment: .top)
                Spacer(minLength: 0)
                VStack(alignment: .leading, spacing: 3) { name }.padding(.trailing, 44)
            }
        }
    }

    private func words(_ style: MixStyle) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            tag(style)
            name
        }
    }

    @ViewBuilder private func tag(_ style: MixStyle) -> some View {
        if let tag = mixTag(mix) { Tag(text: tag, color: style.tag, fill: style.tagFill).accessibilityLabel(tag.capitalized) }
    }

    @ViewBuilder private var name: some View {
        Text(mix.name).role(shape == .small ? .body : .title, weight: .semibold).foregroundStyle(Palette.text)
            .lineLimit(textSize.isAccessibilitySize ? 4 : 2)
        Text(songCount(Int(mix.songCount))).role(.mono).foregroundStyle(Palette.textSecondary)
    }

    private var playButton: some View {
        let sign = services.sign(of: mix)
        return Button { services.play(mix: mix) } label: {
            PlayDisc(size: .item, sign: sign).frame(minWidth: 44, minHeight: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(sign.word) \(mix.name)")
    }
}

/// Mixes side by side, all of them as high as the highest.
struct MixRow: View {
    let mixes: [FfiPlaylist]
    var shape = MixCard.Shape.wide

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(alignment: .top, spacing: 12) { ForEach(mixes, id: \.id) { MixCard(mix: $0, shape: shape) } }
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 16)
        }
    }
}
