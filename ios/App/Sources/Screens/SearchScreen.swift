import SoulbeetCore
import SwiftUI

/// Finds music in the library and in the online catalog. With Offline Only, in the downloads.
struct SearchScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @FocusState private var isTyping: Bool
    @State private var edition: EditionChoice?

    private struct Request: Equatable {
        let words: String
        let moment: AppServices.Moment
        let isOfflineOnly: Bool
    }

    private var isOfflineOnly: Bool { services.connection.settings.isOfflineOnly }

    var body: some View {
        let catalog = services.catalog
        ZStack {
            if catalog.words.unlessBlank == nil {
                Message(
                    title: isOfflineOnly ? "Search Your Downloads" : "Search for Music", icon: "magnifyingglass",
                    text: isOfflineOnly ? offlineText : "Finds songs, albums and artists in your library and online.")
            } else if isOfflineOnly, let library = catalog.library, library.isEmpty {
                Message(title: "Not in Your Downloads", icon: "wifi.slash", text: offlineText)
            } else {
                // Another tab starts at its top.
                results(catalog).id(catalog.tab)
            }
        }
        .pinnedAtTop {
            VStack(spacing: 4) {
                field
                if catalog.words.unlessBlank != nil {
                    TextTabs(
                        tabs: [(.all, "All"), (.tracks, "Tracks"), (.albums, "Albums"), (.artists, "Artists")],
                        chosen: Bindable(catalog).tab
                    )
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .pageTop("Search", .first) {
            ActionMenu("More", systemImage: "ellipsis") {
                Button("Search MusicBrainz", systemImage: "globe") { catalog.searchMusicBrainz() }
                    .disabled(isOfflineOnly || catalog.words.unlessBlank == nil)
                Button("Direct Search", systemImage: "folder.badge.gearshape", action: searchDirectly).disabled(isOfflineOnly)
            }
        }
        .catalogPage(songs: catalog.found?.tracks ?? [])
        .editionSheet($edition)
        .onChange(
            of: Request(words: catalog.words, moment: services.moment, isOfflineOnly: isOfflineOnly), initial: true
        ) { catalog.search() }
    }

    private func searchDirectly() {
        isTyping = false
        services.direct.open()
        navigator.open(.directSearch)
    }

    private var offlineText: String { "Offline Only is on, so search finds only downloaded music." }

    private var field: some View {
        let words = Bindable(services.catalog).words
        return HStack(spacing: 10) {
            Image(systemName: "magnifyingglass").font(.system(size: 17)).foregroundStyle(Palette.textSecondary)
                .accessibilityHidden(true)
            TextField("Search", text: words, prompt: Text("Songs, albums and artists").foregroundStyle(Palette.textMuted))
                .role(.body).foregroundStyle(Palette.text)
                .autocorrectionDisabled()
                .submitLabel(.search)
                .focused($isTyping)
                .accessibilityAddTraits(.isSearchField)
            if !words.wrappedValue.isEmpty {
                Button { words.wrappedValue = "" } label: {
                    Image(systemName: "xmark.circle.fill").font(.system(size: 17)).foregroundStyle(Palette.textSecondary)
                        .frame(width: 44, height: 44).contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear")
            }
        }
        .padding(.leading, 14).padding(.trailing, words.wrappedValue.isEmpty ? 14 : 2)
        .frame(minHeight: 48)
        .card()
        .contentShape(.rect)
        .onTapGesture { isTyping = true }
    }

    private func results(_ catalog: CatalogStore) -> some View {
        let mine = catalog.inLibrary
        return PlainList {
            if isOfflineOnly {
                Label("Offline Only is on. These are your downloads.", systemImage: "wifi.slash")
                    .role(.small).foregroundStyle(Palette.textSecondary)
            }
            if !mine.isEmpty {
                Section { libraryRows(mine) } header: { ListHeading(isOfflineOnly ? "In your downloads" : "In your library") }
            }
            if !isOfflineOnly { Section { catalogRows(catalog) } header: { catalogHeading(catalog) } }
        }
        .scrollDismissesKeyboard(.immediately)
    }

    @ViewBuilder private func libraryRows(_ mine: CatalogStore.Rows<FfiTrack, FfiAlbum, FfiArtist>) -> some View {
        ForEach(mine.artists, id: \.id) { ArtistRow(artist: $0) }
        SongRows(songs: mine.songs)
        ForEach(mine.albums, id: \.id) { album in
            NavigationLink(value: Route.album(id: album.id)) {
                NamedRow(
                    cover: album.coverArtId, icon: "square.stack", name: album.name, detail: "Album · " + album.artistName)
            }
        }
    }

    private func catalogHeading(_ catalog: CatalogStore) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            ListHeading("Catalog")
            if let found = catalog.found {
                Text(providerName(found.provider)).role(.small).foregroundStyle(Palette.textMuted).textCase(nil)
            }
            Spacer()
            if catalog.isAsking, catalog.notice == nil {
                ProgressView().controlSize(.small).accessibilityLabel("Searching")
                    // In the middle of the letters, so that the heading does not grow.
                    .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 6 }
            }
        }
    }

    @ViewBuilder private func catalogRows(_ catalog: CatalogStore) -> some View {
        let found = catalog.inCatalog
        let isAll = catalog.tab == .all
        if !found.isEmpty { FolderNote() }
        if !found.artists.isEmpty { CatalogArtists(artists: found.artists).listRowSeparator(.hidden) }
        if !found.songs.isEmpty {
            if isAll { CatalogSubheading("Tracks") }
            ForEach(Array(found.songs.enumerated()), id: \.offset) { CatalogSongRow(song: $1) }
        }
        if !found.albums.isEmpty {
            if isAll { CatalogSubheading("Albums") }
            ForEach(Array(found.albums.enumerated()), id: \.offset) { _, album in
                CatalogAlbumRow(album: album) { edition = EditionChoice(album: $0) }
            }
        }
        if let gap = catalog.gap, !found.isEmpty {
            WrappingRow(spacing: 12) {
                Text(gapText(gap)).role(.small).foregroundStyle(Palette.textSecondary).frame(minHeight: 44)
                Button { catalog.tryAgain() } label: {
                    Text("Try Again").role(.small, weight: .semibold).foregroundStyle(Palette.green)
                        .frame(minHeight: 44).contentShape(.rect)
                }
                .buttonStyle(.plain).disabled(catalog.isAsking)
            }
            .listRowSeparator(.hidden)
        }
        if let notice = catalog.notice {
            CatalogNotice(notice: notice, searchDirectly: searchDirectly).listRowSeparator(.hidden)
        } else if found.isEmpty, catalog.isAsking {
            Text("Searching the catalog…").role(.body).foregroundStyle(Palette.textSecondary).listRowSeparator(.hidden)
        }
        if catalog.offersMusicBrainz {
            Button { catalog.searchMusicBrainz() } label: {
                HStack(spacing: 6) {
                    Text("Search MusicBrainz").role(.body, weight: .semibold)
                    if catalog.isAsking { ProgressView().controlSize(.small) } else {
                        Image(systemName: "chevron.right").font(.system(size: 13, weight: .semibold))
                    }
                }
                .foregroundStyle(Palette.green).frame(maxWidth: .infinity, minHeight: 44).contentShape(.rect)
            }
            .buttonStyle(.plain).disabled(catalog.isAsking).listRowSeparator(.hidden)
        }
    }
}
