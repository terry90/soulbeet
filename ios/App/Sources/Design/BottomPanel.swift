import SwiftUI

/// The bottom of the Classic look: the player, and the tabs below it.
struct BottomPanel: View {
    let tint: RGB?
    let open: () -> Void
    @Environment(AppServices.self) private var services
    /// The tabs reach a little into the strip that iOS keeps free at the bottom. Not every iPhone has it.
    @State private var strip: CGFloat = 0

    var body: some View {
        let hasPlayer = services.showsPlayer
        VStack(spacing: 0) {
            if hasPlayer {
                PlayerRow(coverSide: 38, open: open).padding(.horizontal, 22).frame(minHeight: 46)
                // A new song ends a drag that began in the one before.
                if let song = services.shown.queue.current { ProgressBar().id(song.id).padding(.horizontal, 22) }
                Rectangle().fill(Palette.border).frame(height: 1).padding(.horizontal, 22)
            }
            TabRow()
        }
        .padding(.top, hasPlayer ? 8 : 4)
        .onGeometryChange(for: CGFloat.self) { min(6, $0.safeAreaInsets.bottom) } action: { strip = $0 }
        .padding(.bottom, -strip)
        // The panel must leave room for the page above it.
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
        .background {
            let shape = UnevenRoundedRectangle(topLeadingRadius: hasPlayer ? 26 : 18, topTrailingRadius: hasPlayer ? 26 : 18)
            shape.fill(Palette.panel)
                .overlay { if hasPlayer, let tint { PanelGradient(tint: tint).clipShape(shape) } }
                .overlay { shape.strokeBorder(Palette.border) }
                // The border belongs to the upper edge only.
                .padding(.horizontal, -1)
                .shadow(color: .black.opacity(0.35), radius: 8)
                .ignoresSafeArea(edges: .bottom)
        }
    }
}

/// The color of the cover, running out towards the bottom. Pure Black stays black.
struct PanelGradient: View {
    let tint: RGB
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    @Environment(\.theme) private var theme

    var body: some View {
        let colors = panelColors(tint: tint).map(\.color)
        GeometryReader { space in
            let (width, height) = (space.size.width, space.size.height)
            // Slightly tilted, and long enough to end in the last corner.
            let slope = 0.364
            let run = (height + slope * width) / (1 + slope * slope)
            LinearGradient(
                stops: [
                    .init(color: colors[0], location: 0), .init(color: colors[1], location: 0.6),
                    .init(color: colors[2], location: 1),
                ],
                startPoint: .topLeading,
                endPoint: UnitPoint(x: run * slope / max(width, 1), y: run / max(height, 1)))
        }
        .opacity(theme == .pureBlack ? 0 : 1)
        .animation(reducesMotion ? nil : .easeInOut(duration: 0.32), value: tint)
    }
}

private struct TabRow: View {
    @Environment(Navigator.self) private var navigator
    @Environment(AppServices.self) private var services

    var body: some View {
        HStack(spacing: 0) {
            ForEach(Navigator.Area.order(in: .classic), id: \.self) { area in
                let isOpen = area == navigator.area
                let count = area == .activity ? services.activityCount : 0
                Button { navigator.select(area) } label: {
                    VStack(spacing: 3) {
                        Image(decorative: "Tabs/\(area)\(isOpen ? "-open" : "")").resizable().frame(width: 22, height: 22)
                            .foregroundStyle(isOpen ? Palette.openTab : Palette.tab)
                            .overlay(alignment: .topTrailing) { CountBadge(count: count).fixedSize().offset(x: 10, y: -5) }
                        Text(area.title).role(.tab, weight: isOpen ? .bold : .medium).foregroundStyle(isOpen ? .white : Palette.tab)
                            .lineLimit(1).minimumScaleFactor(0.7)
                    }
                    .frame(maxWidth: .infinity, minHeight: 50)
                    .contentShape(.rect)
                }
                .buttonStyle(PressedSmaller())
                .accessibilityAddTraits(isOpen ? .isSelected : [])
                .accessibilityValue(countText(count) ?? "")
                .accessibilityShowsLargeContentViewer {
                    Image("Tabs/\(area)")
                    Text(area.title)
                }
            }
        }
        .padding(.horizontal, 12)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Tab Bar")
        .accessibilityAddTraits(.isTabBar)
    }
}

private struct PressedSmaller: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.scaleEffect(configuration.isPressed ? 0.94 : 1)
            .animation(.easeOut(duration: 0.14), value: configuration.isPressed)
    }
}
