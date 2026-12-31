import SoulbeetCore
import SwiftUI

/// A picture of the catalog. Until it is there, a disc stands in for a release, and a sign for an artist.
struct CatalogPicture: View {
    /// Nil when there is nothing to load.
    let source: CatalogCovers.Source?
    let side: CGFloat
    var isArtist = false
    @Environment(AppServices.self) private var services
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    @State private var shown: Shown?
    @State private var loading: CatalogCovers.Source?

    private struct Shown {
        let source: CatalogCovers.Source
        let image: UIImage
    }

    private struct Request: Equatable {
        let source: CatalogCovers.Source?
        let isOfflineOnly: Bool
    }

    var body: some View {
        let covers = services.covers
        // A row can get another release while it still holds the picture of the last one.
        let image = source.flatMap { shown?.source == $0 ? shown?.image : covers.kept($0) }
        ZStack {
            if isArtist {
                Rectangle().fill(Palette.surfaceHighest)
                Image(systemName: "music.mic").font(.system(size: side * 0.35)).foregroundStyle(Palette.textMuted)
            } else {
                VinylDisc(side: side, isLoading: image == nil && source != nil && loading == source)
            }
            if let image { Image(uiImage: image).resizable().scaledToFill().transition(.opacity) }
        }
        .frame(width: side, height: side)
        .clipShape(.rect(cornerRadius: isArtist ? side / 2 : side < 64 ? Corner.xs : Corner.md))
        .accessibilityHidden(true)
        .task(id: Request(source: source, isOfflineOnly: services.connection.settings.isOfflineOnly)) {
            guard let source, shown?.source != source else { return }
            if let kept = covers.kept(source) { return shown = Shown(source: source, image: kept) }
            loading = source
            let image = await covers.image(source)
            guard !Task.isCancelled else { return }
            withAnimation(reducesMotion ? nil : .timingCurve(0.28, 0.04, 0.22, 1, duration: 0.42)) {
                shown = image.map { Shown(source: source, image: $0) }
                loading = nil
            }
        }
    }
}

/// A record on a dark sleeve. Light goes over it only while its cover is loading.
struct VinylDisc: View {
    let side: CGFloat
    let isLoading: Bool
    @Environment(\.accessibilityReduceMotion) private var reducesMotion

    var body: some View {
        let width = side * 0.84
        ZStack {
            sleeve
            disc(width).frame(width: width, height: width)
                .overlay { if isLoading, !reducesMotion { Glint(side: width * 1.5) } }
                .clipShape(.circle)
        }
        .frame(width: side, height: side)
    }

    private var sleeve: some View {
        LinearGradient(
            stops: [
                .init(color: Color(rgb: 0x4C2B5B), location: 0), .init(color: Color(rgb: 0x261635), location: 0.71),
                .init(color: Color(rgb: 0x42244B), location: 1),
            ], startPoint: .topLeading, endPoint: .bottomTrailing
        )
        .overlay {
            RadialGradient(
                colors: [Color(rgb: 0x674470), Color(rgb: 0x674470, opacity: 0)], center: UnitPoint(x: 0.09, y: 0), startRadius: 0,
                endRadius: side)
        }
    }

    private func disc(_ width: CGFloat) -> some View {
        ZStack {
            Circle().fill(AngularGradient(stops: Self.shine, center: .center, angle: .degrees(-77)))
            ForEach(4..<10, id: \.self) { groove in
                Circle().strokeBorder(Color(rgb: 0xDAC7EE, opacity: 0.09), lineWidth: 0.5)
                    .frame(width: width * CGFloat(groove) / 10, height: width * CGFloat(groove) / 10)
            }
            Circle().strokeBorder(Color(rgb: 0x0A0910), lineWidth: width * 0.03)
            Circle().strokeBorder(Color(rgb: 0xA28ABC, opacity: 0.4), lineWidth: 0.5)
            label(width * 0.34)
        }
    }

    private func label(_ width: CGFloat) -> some View {
        ZStack {
            Circle().fill(
                LinearGradient(
                    stops: [
                        .init(color: Color(rgb: 0xFFD4AC), location: 0), .init(color: Color(rgb: 0xF981CD), location: 0.42),
                        .init(color: Color(rgb: 0xB642A9), location: 1),
                    ], startPoint: .topLeading, endPoint: .bottomTrailing))
            Circle().strokeBorder(Color(rgb: 0x0C0812), lineWidth: 0.5)
            Circle().fill(Color(rgb: 0x12091C)).frame(width: width * 0.16, height: width * 0.16)
        }
        .frame(width: width, height: width)
    }

    /// Two broad reflections, as on black vinyl under a lamp. By degrees.
    private static let shine: [Gradient.Stop] = {
        let colors: [(rgb: UInt32, degrees: Double)] = [
            (0x0B0A12, 0), (0x0B0A12, 8), (0x433C50, 43), (0x17151E, 53), (0x211F2E, 59), (0x0B0A11, 83), (0x0B0A11, 165),
            (0x262431, 199), (0x51455E, 222), (0x161420, 232), (0x393444, 240), (0x0A0911, 260), (0x0A0911, 360),
        ]
        return colors.map { Gradient.Stop(color: Color(rgb: $0.rgb), location: $0.degrees / 360) }
    }()
}

/// Goes across again and again for as long as it is there.
private struct Glint: View {
    let side: CGFloat
    @State private var isAcross = false

    var body: some View {
        LinearGradient(
            stops: [
                .init(color: Color(rgb: 0xF8DAFF, opacity: 0), location: 0.24), .init(color: Color(rgb: 0xF8DAFF, opacity: 0.13), location: 0.42),
                .init(color: Color(rgb: 0xF5E1FF, opacity: 0.32), location: 0.48), .init(color: Color(rgb: 0xE0C4EF, opacity: 0.15), location: 0.54),
                .init(color: Color(rgb: 0xE0C4EF, opacity: 0), location: 0.68),
            ], startPoint: UnitPoint(x: -0.1, y: 0.21), endPoint: UnitPoint(x: 1.1, y: 0.79)
        )
        .frame(width: side, height: side)
        .offset(x: side * (isAcross ? 0.64 : -0.56))
        .animation(.timingCurve(0.36, 0.03, 0.35, 0.98, duration: 2.2).repeatForever(autoreverses: false), value: isAcross)
        .onAppear { isAcross = true }
    }
}
