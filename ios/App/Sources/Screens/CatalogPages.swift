import SoulbeetCore
import SwiftUI

/// Reads a page of the catalog once, and says why it did not come.
private struct CatalogLoaded<Page: Sendable, Head: View, Content: View>: View {
    /// A page that comes back into sight was read already.
    @Binding var page: Page?
    /// Whether there is nothing more to wait for.
    var isWhole: (Page) -> Bool = { _ in true }
    let load: () async -> Result<Page, CatalogStore.Miss>
    /// Other ways on when the catalog does not have it any more.
    var links: [NoticeLink] = []
    /// What is known of it without the page.
    @ViewBuilder let head: (FfiCatalogEnd) -> Head
    @ViewBuilder let content: (Page) -> Content
    @Environment(AppServices.self) private var services
    @State private var miss: FfiCatalogEnd?
    @State private var tries = 0
    @State private var isAsking = false

    private struct Request: Equatable {
        let tries: Int
        let isOfflineOnly: Bool
    }

    var body: some View {
        let isOfflineOnly = services.connection.settings.isOfflineOnly
        ZStack {
            if let page {
                content(page)
            } else if isOfflineOnly {
                Message(title: "Offline Only Is On", icon: "wifi.slash", text: "Turn it off to see the catalog.")
            } else if let miss {
                let words = catalogWords(miss, tab: .all)
                ScrollView {
                    VStack(spacing: 24) {
                        head(miss)
                        NoticeCard(
                            title: words.title, text: miss.why.canRetry ? "Try “\(miss.words)” again." : words.text,
                            isAway: miss.why != .notThere, retry: miss.why.canRetry ? { tries += 1 } : nil, isAsking: isAsking,
                            links: miss.why == .notThere ? links : [])
                    }
                    .padding(16)
                }
            } else {
                ProgressView().accessibilityLabel("Loading").frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: Request(tries: tries, isOfflineOnly: isOfflineOnly)) {
            guard page.map(isWhole) != true, !isOfflineOnly else { return }
            isAsking = true
            let answer = await load()
            guard !Task.isCancelled else { return }
            isAsking = false
            switch answer {
            case .success(let new): page = new
            case .failure(let why): if page == nil { miss = why.end }
            }
        }
    }
}

struct OnlineAlbumScreen: View {
    /// What the row it was opened from knew.
    let album: FfiOnlineAlbumMatch
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @State private var page: FfiRemoteAlbumDetail?
    @State private var edition: EditionChoice?

    var body: some View {
        CatalogLoaded(
            page: $page, load: { await services.catalog.album(album) },
            links: [NoticeLink(title: "Choose Edition") { edition = EditionChoice(album: album) }]
        ) { miss in
            header(FfiRemoteAlbumDetail(album: album, tracks: []), services.requests.slot(of: album), isGone: miss.why == .notThere)
        } content: { page in
            let slot = services.requests.slot(of: page.album)
            let discs = albumDiscs(page.tracks)
            PlainList {
                header(page, slot)
                FolderNote()
                if page.tracks.isEmpty {
                    Text("The catalog has no songs of this release.").role(.body).foregroundStyle(Palette.textSecondary)
                }
                ForEach(discs) { disc in
                    if discs.count > 1 { CatalogSubheading("Disc \(disc.id)") }
                    ForEach(Array(disc.songs.enumerated()), id: \.offset) { _, entry in
                        CatalogSongRow(song: entry.song, number: entry.number, albumIsComing: slot.kind == "getting")
                    }
                }
            }
        }
        .pageTop("")
        .catalogPage(songs: page?.tracks ?? [])
        .clips(of: page?.tracks ?? [], isSettled: page != nil)
        .editionSheet($edition)
    }

    /// One that is gone from the catalog keeps its names, and only another edition can still be downloaded.
    private func header(_ page: FfiRemoteAlbumDetail, _ slot: CatalogSlot, isGone: Bool = false) -> some View {
        let album = page.album
        let songs = album.trackCount.map { $0 == 1 ? "1 track" : "\($0) tracks" }
        let facts = editionFacts(album)
        let sign = slot == .ready ? services.sign(of: album) : .play
        return VStack(spacing: 6) {
            CatalogPicture(source: services.covers.source(of: album), side: 220).padding(.bottom, 8)
            Text(album.title).role(.titleLarge).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            if let artist = album.artist.unlessBlank {
                Button { openArtist(page) } label: {
                    Text(artist).role(.body, weight: .semibold).foregroundStyle(Palette.green)
                        .frame(minHeight: 44).padding(.vertical, -10).contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityHint("Opens the artist")
            }
            SlotText(slot: slot, line: (releaseFacts(album) + [songs].compactMap { $0 }).joined(separator: " · "))
            if !facts.isEmpty { Text(facts.joined(separator: " · ")).role(.small).foregroundStyle(Palette.textMuted) }
            if !isGone || slot == .ready {
                HStack(spacing: 4) {
                    SlotButton(slot: slot, title: album.title, isSong: false, sign: sign, isHead: true) { services.press(album) }
                    MoreButton(title: album.title) {
                        AlbumEntries(album: album, slot: slot) { edition = EditionChoice(album: album) }
                    }
                }
                .background(alignment: .bottom) { SlotLine(slot: slot) }
            }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .listRowSeparator(.hidden)
    }

    private func openArtist(_ page: FfiRemoteAlbumDetail) {
        let id = ([page.album.artistId] + page.tracks.map(\.artistId)).lazy.compactMap { $0?.unlessBlank }.first
        if let id { return navigator.open(.onlineArtist(id: id, name: page.album.artist)) }
        services.direct.leave()
        services.catalog.find(artist: page.album.artist)
        navigator.showSearch()
    }
}

struct OnlineArtistScreen: View {
    let id: String
    let name: String
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @State private var page: ArtistPage?
    @State private var kind: ReleaseKind?
    @AccessibilityFocusState private var focused: String?
    @State private var edition: EditionChoice?

    var body: some View {
        CatalogLoaded(page: $page, isWhole: { !$0.detail.albumsPending }, load: load) { _ in
            Text(name).role(.titleLarge).foregroundStyle(Palette.text).multilineTextAlignment(.center).accessibilityAddTraits(.isHeader)
        } content: { shown in
            let page = shown.detail
            PlainList {
                header(page)
                if page.topTracks.isEmpty, page.albums.isEmpty, page.albumsPending {
                    ProgressView().accessibilityLabel("Loading").frame(maxWidth: .infinity).listRowSeparator(.hidden)
                } else if page.topTracks.isEmpty, page.albums.isEmpty {
                    Text("The catalog has nothing of this artist.").role(.body).foregroundStyle(Palette.textSecondary)
                } else {
                    FolderNote()
                }
                if !page.topTracks.isEmpty {
                    CatalogSubheading("Top Tracks")
                    ForEach(named(page.topTracks, by: { $0.key ?? $0.id })) { CatalogSongRow(song: $0.row) }
                }
                if !page.albums.isEmpty { releases(page, late: shown.late.count) }
            }
        }
        .pageTop("")
        .catalogPage(songs: page?.detail.topTracks ?? [])
        .clips(of: page?.detail.topTracks ?? [], isSettled: page != nil)
        .editionSheet($edition)
        .onChange(of: page?.late.count ?? 0) { _, late in
            if late > 0 { AccessibilityNotification.Announcement("\(late) more to show").post() }
        }
    }

    private func load() async -> Result<ArtistPage, CatalogStore.Miss> {
        let answer = await services.catalog.artist(id: id, name: name) { page = .after(page, $0) }
        return answer.map { .after(page, $0) }
    }

    /// The first of the late ones is read out next.
    private func showLate() {
        let first = page?.late.first?.id
        kind = nil
        page?.showLate()
        focused = first
    }

    @ViewBuilder private func releases(_ page: FfiRemoteArtistDetail, late: Int) -> some View {
        let kinds = ReleaseKind.allCases.filter { kind in page.albums.contains { ReleaseKind($0) == kind } }
        let shown = kind.flatMap { kinds.contains($0) ? $0 : nil }
        CatalogSubheading("Albums, EPs & Singles") {
            if late > 0 {
                Button(action: showLate) {
                    Text("Show \(late) more").role(.small, weight: .semibold).foregroundStyle(Palette.green)
                        .frame(minHeight: 44).contentShape(.rect)
                }
                .buttonStyle(.plain)
            }
        }
        .onAppear { self.page?.hasSeenAlbums = true }
        if !page.complete {
            Text("Not all are listed.").role(.small).foregroundStyle(Palette.textMuted).listRowSeparator(.hidden)
        }
        if kinds.count > 1 {
            TextTabs(tabs: [(nil, "All")] + kinds.map { ($0, $0.title) }, chosen: Binding { shown } set: { kind = $0 })
                .listRowSeparator(.hidden)
        }
        ForEach(named(page.albums.filter { shown == nil || ReleaseKind($0) == shown }, by: \.id)) { album in
            CatalogAlbumRow(album: album.row, isOfArtist: true) { edition = EditionChoice(album: $0) }
                .accessibilityFocused($focused, equals: album.row.id)
        }
    }

    private func header(_ page: FfiRemoteArtistDetail) -> some View {
        let artist = page.artist
        let facts = [artist.disambiguation?.unlessBlank, fansText(artist.fanCount)].compactMap { $0 }
        return VStack(spacing: 6) {
            CatalogPicture(source: services.covers.source(of: artist), side: 140, isArtist: true).padding(.bottom, 8)
            Text(artist.name).role(.titleLarge).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            if !facts.isEmpty { Text(facts.joined(separator: " · ")).role(.small).foregroundStyle(Palette.textSecondary) }
            if !page.others.isEmpty {
                Text("Other artists named \(artist.name)").role(.small).foregroundStyle(Palette.textMuted).padding(.top, 8)
                WrappingRow(spacing: 8, lineSpacing: 8) {
                    ForEach(page.others, id: \.id) { other in
                        Button { navigator.open(.onlineArtist(id: other.id, name: other.name)) } label: {
                            Text(other.disambiguation?.unlessBlank.map { "\(other.name) (\($0))" } ?? other.name)
                                .role(.small).foregroundStyle(Palette.text)
                                .padding(.horizontal, 12).frame(minHeight: 44).card(corner: Corner.sm).contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .listRowSeparator(.hidden)
    }
}

/// An album whose editions are shown.
struct EditionChoice: Identifiable {
    let album: FfiOnlineAlbumMatch
    var id: String { album.id }
}

extension View {
    func editionSheet(_ choice: Binding<EditionChoice?>) -> some View {
        sheet(item: choice) { EditionsScreen(album: $0.album) }
    }
}

/// The same album from other years and countries. A tap opens that one.
struct EditionsScreen: View {
    let album: FfiOnlineAlbumMatch
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @Environment(\.dismiss) private var dismiss
    @State private var editions: [Edition]?
    @State private var problem: String?
    @State private var tries = 0

    var body: some View {
        NavigationStack {
            Group {
                if let editions, !editions.isEmpty {
                    PlainList {
                        VStack(alignment: .leading, spacing: 4) {
                            Text("\(album.title) · \(album.artist)").role(.body).foregroundStyle(Palette.text)
                            Text("Tap an edition to see its songs.").role(.small).foregroundStyle(Palette.textSecondary)
                        }
                        FolderNote()
                        let lines = editionLines(editions)
                        ForEach(Array(zip(editions, lines)), id: \.0.id) { row($0, $1) }
                    }
                } else if editions != nil {
                    Message(title: "No Other Editions", icon: "opticaldisc", text: "This is the only edition known for this album.")
                } else if let problem {
                    Message(title: "Couldn’t Load the Editions", icon: "exclamationmark.triangle", text: problem) {
                        Button("Try Again") { tries += 1 }.buttonStyle(FilledButton())
                    }
                } else {
                    ProgressView().accessibilityLabel("Loading").frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .pageTop("Choose Edition", .sheet) { Button("Done") { dismiss() } }
        }
        .task(id: tries) {
            problem = nil
            do { editions = try await services.requests.editions(of: album) } catch {
                if !Task.isCancelled { problem = plainText(error) }
            }
        }
    }

    private func row(_ edition: Edition, _ line: String) -> some View {
        let isWaiting = services.requests.folder == .missing
        let about = edition.disambiguation?.unlessBlank
        return HStack(spacing: 0) {
            Button {
                dismiss()
                navigator.open(.onlineAlbum(album.edition(edition)))
            } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(edition.title).role(.body).foregroundStyle(Palette.text)
                    if let about { Text(about).role(.small).foregroundStyle(Palette.pink) }
                    Text(line).role(.small).foregroundStyle(Palette.textSecondary)
                }
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityHint("Opens this edition")
            Button {
                services.requests.get(album.edition(edition))
                dismiss()
            } label: {
                Image(systemName: "arrow.down.to.line").font(.system(size: 18, weight: .medium)).foregroundStyle(Palette.green)
                    .frame(width: 44, height: 44).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .disabled(isWaiting).opacity(isWaiting ? 0.4 : 1)
            // The other editions have the same title.
            .accessibilityLabel("Download \([edition.title, about, line].compactMap(\.self).joined(separator: ", "))")
        }
    }
}
