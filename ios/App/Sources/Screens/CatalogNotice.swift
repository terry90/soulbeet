import SoulbeetCore
import SwiftUI

/// A link in the words of a page. Several can stand side by side.
struct NoticeLink: Identifiable {
    let title: String
    var isWorking = false
    let action: () -> Void
    var id: String { title }
}

/// One card for every way a question ends without rows.
struct NoticeCard: View {
    let title: String
    var text: String?
    /// Something could not be reached.
    var isAway = false
    /// Nil: asking again would not help.
    var retry: (() -> Void)?
    var isAsking = false
    var links: [NoticeLink] = []

    var body: some View {
        let isBusy = isAsking || links.contains(where: \.isWorking)
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 12) {
                if isAway {
                    Image(systemName: "antenna.radiowaves.left.and.right.slash").font(.system(size: 20)).foregroundStyle(Palette.gold)
                        .accessibilityHidden(true)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).role(.body, weight: .semibold).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
                    if let text { Text(text).role(.small).foregroundStyle(Palette.textSecondary) }
                }
                // Next to other texts in one row, it would be cut.
                .fixedSize(horizontal: false, vertical: true)
            }
            if let retry {
                Button(action: retry) {
                    HStack(spacing: 8) {
                        if isAsking { ProgressView().tint(Palette.greenInk) } else { Image(systemName: "arrow.clockwise") }
                        Text("Try Again")
                    }
                }
                .buttonStyle(FilledButton())
                .allowsHitTesting(!isBusy)
                .accessibilityValue(isAsking ? "Loading" : "")
            }
            if !links.isEmpty {
                WrappingRow(spacing: 24) {
                    ForEach(links) { link in
                        Button(action: link.action) {
                            HStack(spacing: 6) {
                                Text(link.title).role(.body, weight: .semibold).foregroundStyle(Palette.green)
                                if link.isWorking { ProgressView().controlSize(.small).tint(Palette.green) }
                            }
                            .frame(minHeight: 44).contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .allowsHitTesting(!isBusy)
                    }
                }
            }
        }
        .padding(.horizontal, 16).padding(.top, 14).padding(.bottom, links.isEmpty ? 14 : 4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(corner: Corner.lg)
    }
}

/// In the place of the catalog's rows on the page Search.
struct CatalogNotice: View {
    let notice: CatalogStore.Notice
    let trySources: () -> Void
    @Environment(AppServices.self) private var services

    var body: some View {
        let catalog = services.catalog
        let end = notice.end
        let words = catalogWords(end, tab: catalog.tab)
        NoticeCard(
            title: words.title, text: words.text, isAway: end.why.canRetry || end.why.needsServer,
            retry: end.why.canRetry ? { catalog.tryAgain() } : nil, isAsking: notice.isAsking && !notice.isAskingMusicBrainz,
            links: links(end, catalog))
    }

    private func links(_ end: FfiCatalogEnd, _ catalog: CatalogStore) -> [NoticeLink] {
        var links: [NoticeLink] = []
        if end.offersMusicbrainz {
            links.append(NoticeLink(title: "Search MusicBrainz", isWorking: notice.isAskingMusicBrainz) { catalog.searchMusicBrainz() })
        }
        if end.offersAll { links.append(NoticeLink(title: "Show All") { catalog.tab = .all }) }
        if end.wasMusicbrainz, !end.why.canRetry, !end.why.needsServer, !end.offersAll {
            links.append(NoticeLink(title: "Search the Usual Catalog", isWorking: notice.isAsking) { catalog.searchCatalog() })
        }
        // The services may have what no catalog knows.
        if !end.why.needsServer, !end.offersAll { links.append(NoticeLink(title: "Try Sources", action: trySources)) }
        return links
    }
}

/// Side by side, and in the next line where there is no room.
struct WrappingRow: Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 0

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        place(subviews, in: proposal.width ?? .infinity).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, frame) in zip(subviews, place(subviews, in: bounds.width).frames) {
            view.place(at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY), proposal: ProposedViewSize(frame.size))
        }
    }

    private func place(_ views: Subviews, in width: CGFloat) -> (size: CGSize, frames: [CGRect]) {
        var frames: [CGRect] = []
        var (x, y, height, widest) = (CGFloat.zero, CGFloat.zero, CGFloat.zero, CGFloat.zero)
        for view in views {
            let size = view.sizeThatFits(ProposedViewSize(width: width, height: nil))
            // The widths do not add up exactly.
            if x > 0, x + size.width > width + 0.01 {
                (x, y) = (0, y + height + lineSpacing)
                height = 0
            }
            frames.append(CGRect(origin: CGPoint(x: x, y: y), size: size))
            x += size.width + spacing
            height = max(height, size.height)
            widest = max(widest, x - spacing)
        }
        return (CGSize(width: widest, height: y + height), frames)
    }
}
