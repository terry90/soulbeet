import SoulbeetCore
import SwiftUI

/// Reads a page of the catalog once, and says why it did not come.
private struct CatalogLoaded<Page: Sendable, Content: View>: View {
    /// A page that comes back into sight was read already.
    @Binding var page: Page?
    let load: () async -> Result<Page, CatalogStore.Miss>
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
                    NoticeCard(
                        title: words.title, text: miss.why.canRetry ? "Try “\(miss.words)” again." : words.text,
                        isAway: miss.why != .notThere, retry: miss.why.canRetry ? { tries += 1 } : nil, isAsking: isAsking
                    )
                    .padding(16)
                }
            } else {
                ProgressView().accessibilityLabel("Loading").frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: Request(tries: tries, isOfflineOnly: isOfflineOnly)) {
            guard page == nil, !isOfflineOnly else { return }
            isAsking = true
            let answer = await load()
            guard !Task.isCancelled else { return }
            isAsking = false
            switch answer {
            case .success(let new): page = new
            case .failure(let why): miss = why.end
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
        CatalogLoaded(page: $page, load: { await services.catalog.album(album) }) { page in
            let slot = services.requests.slot(of: page.album)
            PlainList {
                header(page, slot)
                FolderNote()
                if page.tracks.isEmpty {
                    Text("The catalog has no songs of this release.").role(.body).foregroundStyle(Palette.textSecondary)
                }
                ForEach(Array(page.tracks.enumerated()), id: \.offset) { index, song in
                    CatalogSongRow(song: song, number: index + 1, albumIsComing: slot.kind == "getting")
                }
            }
        }
        .pageTop("")
        .catalogPage(songs: page?.tracks ?? [])
        .editionSheet($edition)
    }

    private func header(_ page: FfiRemoteAlbumDetail, _ slot: CatalogSlot) -> some View {
        let album = page.album
        let songs = album.trackCount.map { $0 == 1 ? "1 track" : "\($0) tracks" }
        return VStack(spacing: 6) {
            WebPicture(address: album.coverUrl, side: 220, icon: "square.stack").padding(.bottom, 8)
            Text(album.title).role(.titleLarge).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            if let artist = album.artist.unlessBlank {
                Button { openArtist(page) } label: {
                    Text(artist).role(.body, weight: .semibold).foregroundStyle(Palette.green)
                        .frame(minHeight: 44).padding(.vertical, -10).contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityHint("Opens the artist")
            }
            SlotText(slot: slot, line: (releaseFacts(album) + [songs].compactMap { $0 }).joined(separator: " · "))
            HStack(spacing: 4) {
                SlotButton(slot: slot, title: album.title, isSong: false) { services.press(album) }
                MoreButton(title: album.title) {
                    AlbumEntries(album: album, slot: slot) { edition = EditionChoice(album: album) }
                }
            }
            .background(alignment: .bottom) { SlotLine(slot: slot) }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .listRowSeparator(.hidden)
    }

    private func openArtist(_ page: FfiRemoteAlbumDetail) {
        let id = ([page.album.artistId] + page.tracks.map(\.artistId)).lazy.compactMap { $0?.unlessBlank }.first
        if let id { return navigator.open(.onlineArtist(id: id, name: page.album.artist)) }
        services.catalog.find(artist: page.album.artist)
        navigator.showSearch()
    }
}

struct OnlineArtistScreen: View {
    let id: String
    let name: String
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @State private var page: FfiRemoteArtistDetail?
    @State private var kind: ReleaseKind?
    @State private var edition: EditionChoice?

    var body: some View {
        CatalogLoaded(page: $page, load: { await services.catalog.artist(id: id, name: name) }) { page in
            PlainList {
                header(page)
                if page.topTracks.isEmpty, page.albums.isEmpty {
                    Text("The catalog has nothing of this artist.").role(.body).foregroundStyle(Palette.textSecondary)
                } else {
                    FolderNote()
                }
                if !page.topTracks.isEmpty {
                    CatalogSubheading("Top Tracks")
                    ForEach(Array(page.topTracks.enumerated()), id: \.offset) { CatalogSongRow(song: $1) }
                }
                if !page.albums.isEmpty { releases(page) }
            }
        }
        .pageTop("")
        .catalogPage(songs: page?.topTracks ?? [])
        .editionSheet($edition)
    }

    @ViewBuilder private func releases(_ page: FfiRemoteArtistDetail) -> some View {
        let kinds = ReleaseKind.allCases.filter { kind in page.albums.contains { ReleaseKind($0) == kind } }
        let shown = kind.flatMap { kinds.contains($0) ? $0 : nil }
        CatalogSubheading("Albums, EPs & Singles")
        if !page.complete {
            Text("Not all are listed.").role(.small).foregroundStyle(Palette.textMuted).listRowSeparator(.hidden)
        }
        if kinds.count > 1 {
            TextTabs(tabs: [(nil, "All")] + kinds.map { ($0, $0.title) }, chosen: Binding { shown } set: { kind = $0 })
                .listRowSeparator(.hidden)
        }
        ForEach(Array(page.albums.filter { shown == nil || ReleaseKind($0) == shown }.enumerated()), id: \.offset) { _, album in
            CatalogAlbumRow(album: album, isOfArtist: true) { edition = EditionChoice(album: $0) }
        }
    }

    private func header(_ page: FfiRemoteArtistDetail) -> some View {
        let artist = page.artist
        let facts = [artist.disambiguation?.unlessBlank, fansText(artist.fanCount)].compactMap { $0 }
        return VStack(spacing: 6) {
            WebPicture(address: artist.pictureUrl, side: 140, icon: "music.mic", isRound: true).padding(.bottom, 8)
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

/// The same album from other years and countries. A tap downloads that one.
struct EditionsScreen: View {
    let album: FfiOnlineAlbumMatch
    @Environment(AppServices.self) private var services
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
                            Text("Tap an edition to download it to your library.").role(.small).foregroundStyle(Palette.textSecondary)
                        }
                        FolderNote()
                        ForEach(editions) { row($0) }
                    }
                } else if editions != nil {
                    Message(title: "No Other Editions", icon: "opticaldisc", text: "MusicBrainz has no editions of “\(album.title)”.")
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

    private func row(_ edition: Edition) -> some View {
        let songs = edition.trackCount == 1 ? "1 track" : "\(edition.trackCount) tracks"
        let facts = [edition.year, edition.country, edition.format].compactMap { $0?.unlessBlank } + [songs]
        return Button {
            services.requests.get(album.edition(edition))
            dismiss()
        } label: {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(edition.title).role(.body).foregroundStyle(Palette.text)
                    if let about = edition.disambiguation?.unlessBlank { Text(about).role(.small).foregroundStyle(Palette.pink) }
                    Text(facts.joined(separator: " · ")).role(.small).foregroundStyle(Palette.textSecondary)
                }
                Spacer(minLength: 0)
                Image(systemName: "arrow.down.to.line").font(.system(size: 18, weight: .medium)).foregroundStyle(Palette.green)
                    .accessibilityHidden(true)
            }
            .frame(minHeight: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(services.requests.folder == .missing)
        .opacity(services.requests.folder == .missing ? 0.4 : 1)
        .accessibilityElement(children: .combine)
        .accessibilityHint("Downloads this edition")
    }
}
