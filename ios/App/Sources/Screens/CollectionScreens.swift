import SoulbeetCore
import SwiftUI

struct AlbumGrid: View {
    let albums: [FfiAlbum]
    @ScaledMetric(relativeTo: .subheadline) private var width: CGFloat = 150

    var body: some View {
        GeometryReader { space in
            let inner = space.size.width - 32
            let columns = max(1, Int((inner + 16) / (width + 16)))
            let side = max(0, (inner - CGFloat(columns - 1) * 16) / CGFloat(columns))
            ScrollView {
                LazyVGrid(
                    columns: Array(repeating: GridItem(.fixed(side), spacing: 16, alignment: .top), count: columns),
                    spacing: 20
                ) {
                    ForEach(albums, id: \.id) { album in
                        AlbumCard(album: album, side: side)
                    }
                }
                .padding(16)
            }
        }
    }
}

struct AlbumsList: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let order = services.choices.order(of: .albums)
        Loaded(
            emptyText: "No Albums", emptyIcon: "square.stack", order: order, load: { try await services.library.albums(by: order) },
            isEmpty: \.isEmpty
        ) {
            AlbumGrid(albums: $0).pageActions { SortMenu(list: .albums) }
        }
    }
}

struct ArtistRow: View {
    let artist: FfiArtist
    @Environment(AppServices.self) private var services

    var body: some View {
        NavigationLink(value: Route.artist(id: artist.id)) {
            HStack(spacing: 12) {
                CoverView(id: artist.coverArtId, side: 44, icon: "music.mic").clipShape(.circle)
                Text(artist.name).role(.body).foregroundStyle(Palette.text)
            }
        }
        .holdMenu { StartRadioButton { services.startRadio(from: artist) } }
    }
}

struct ArtistsList: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        Loaded(emptyText: "No Artists", emptyIcon: "music.mic", load: services.library.artists, isEmpty: \.isEmpty) { artists in
            PlainList { ForEach(artists, id: \.id) { ArtistRow(artist: $0) } }
        }
    }
}

struct SongsList: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let order = services.choices.order(of: .songs)
        Loaded(
            emptyText: "No Songs", emptyIcon: "music.note", order: order, load: { try await services.library.songs(by: order) },
            isEmpty: \.isEmpty
        ) { songs in
            PlainList {
                PlayRow(songs: songs)
                SongRows(songs: songs)
            }
            .pageActions { SortMenu(list: .songs) }
        }
    }
}

struct PlaylistsList: View {
    @Environment(AppServices.self) private var services
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    /// The pinned ones have handles. Dragging without them would open the menu of the row and choose something in it.
    @State private var isArranging = false
    @State private var canArrange = false

    var body: some View {
        Loaded(
            emptyText: "", emptyIcon: "", load: services.library.playlists, isEmpty: { _ in false }
        ) { playlists in
            if playlists.isEmpty {
                NothingHere(text: "No Playlists", icon: "music.note.list") {
                    VStack(spacing: 12) {
                        newButton.buttonStyle(FilledButton())
                        importButton.buttonStyle(FilledButton())
                    }
                }
                    .onAppear { canArrange = false }
            } else {
                list(playlists)
            }
        }
        .pageActions {
            if isArranging {
                Button("Done") { arrange(false) }
            } else {
                ActionMenu("More", systemImage: "ellipsis") {
                    newButton
                    importButton
                    if canArrange { arrangeButton }
                }
            }
        }
        .task { await services.playlists.lookUpVisibility() }
        // One may be deleted on the server meanwhile.
        .onChange(of: canArrange) { if !canArrange { arrange(false) } }
    }

    private func list(_ playlists: [FfiPlaylist]) -> some View {
        let pins = services.choices.pinnedPlaylists
        // Without those that are not in the library now.
        let shownPins = pins.filter { id in playlists.contains { $0.id == id } }
        let all = pinnedFirst(playlists, pins: pins)
        return PlainList {
            // iOS takes a row back that is dropped among those that cannot move, so they are gone meanwhile.
            ForEach(isArranging ? Array(all.prefix(shownPins.count)) : all, id: \.id) { playlist in
                let isPinned = pins.contains(playlist.id)
                NavigationLink(value: Route.playlist(id: playlist.id, name: playlist.name)) {
                    NamedRow(
                        cover: playlist.coverArtId, icon: "music.note.list", name: playlist.name,
                        detail: songCount(Int(playlist.songCount)), side: 52, isPinned: isPinned)
                }
                .swipeActions(edge: .leading) { pinButton(playlist.id, isPinned: isPinned).tint(Palette.surfaceHighest) }
                .holdMenu {
                    if !isArranging {
                        pinButton(playlist.id, isPinned: isPinned)
                        if isPinned, canArrange { arrangeButton }
                        PlaylistActions(playlist: playlist)
                    }
                }
                .navigationLinkIndicatorVisibility(isArranging ? .hidden : .automatic)
                .moveDisabled(!isArranging)
            }
            .onMove { services.choices.arrangePins(moved(shownPins, from: $0, to: $1)) }
        }
        .animation(reducesMotion ? nil : .snappy, value: pins)
        .environment(\.editMode, .constant(isArranging ? .active : .inactive))
        .onChange(of: shownPins.count > 1, initial: true) { canArrange = $1 }
    }

    private var newButton: some View {
        Button("New Playlist", systemImage: "plus") { services.playlists.form = .new }
    }

    private var importButton: some View {
        Button("Import Playlist", systemImage: "square.and.arrow.down") { services.playlists.form = .bring }
    }

    private var arrangeButton: some View {
        Button("Rearrange Pins", systemImage: "line.3.horizontal") { arrange(true) }
    }

    private func arrange(_ on: Bool) { withAnimation(reducesMotion ? nil : .snappy) { isArranging = on } }

    private func pinButton(_ id: String, isPinned: Bool) -> some View {
        Button(isPinned ? "Unpin" : "Pin", systemImage: isPinned ? "pin.slash" : "pin") {
            services.choices.setPinned(!isPinned, playlist: id)
        }
    }
}

/// A cover with a name and something about it.
struct NamedRow: View {
    let cover: String?
    let icon: String
    let name: String
    let detail: String?
    var side: CGFloat = 44
    var isPinned = false
    @ScaledMetric(relativeTo: .footnote) private var pinSize: CGFloat = 11
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        HStack(spacing: 12) {
            // Large text needs the whole width.
            if !textSize.isAccessibilitySize { CoverView(id: cover, side: side, icon: icon) }
            VStack(alignment: .leading, spacing: 2) {
                Text(name).role(.body).foregroundStyle(Palette.text)
                if isPinned || detail != nil {
                    HStack(spacing: 6) {
                        if isPinned {
                            Image(systemName: "pin.fill").font(.system(size: pinSize)).foregroundStyle(Palette.green)
                                .accessibilityLabel("Pinned")
                        }
                        if let detail { Text(detail).role(.small).foregroundStyle(Palette.textSecondary) }
                    }
                }
            }
        }
    }
}

struct FavoritesList: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let order = services.choices.order(of: .favorites)
        Loaded(
            emptyText: "No Favorites", emptyIcon: "heart", order: order,
            load: { await sortedAside(try await services.library.favorites(), by: order, given: .newestFirst) }, isEmpty: \.isEmpty
        ) { songs in
            PlainList {
                PlayRow(songs: songs)
                SongRows(songs: songs)
            }
            .pageActions { SortMenu(list: .favorites) }
        }
    }
}

/// A playlist can hold a song twice, so the place in the list is part of the identity.
struct SongRows: View {
    let songs: [FfiTrack]
    var showsNumbers = false
    var hasDiscs = false
    /// When this is a part of a longer list: that list, and where this part begins.
    var whole: [FfiTrack]?
    var start = 0
    var playlist: String?
    /// Gets the place in the list.
    var remove: ((Int) -> Void)?
    @Environment(AppServices.self) private var services

    var body: some View {
        ForEach(Array(songs.enumerated()), id: \.offset) { index, song in
            SongRow(
                song: song, lead: showsNumbers ? .number(song.trackNumber) : .cover, hasDisc: hasDiscs,
                remove: remove.map { remove in { remove(start + index) } }
            ) {
                services.play(whole ?? songs, at: start + index, playlist: playlist)
            }
        }
    }
}

/// Starts a list. With `download`, for an album or playlist, there is also a button for that.
/// With `album` or `playlist`, the large button also pauses it.
struct PlayRow: View {
    let songs: [FfiTrack]
    var playlist: String?
    var album: FfiAlbum?
    var download: (target: FfiPinTarget, name: String)?
    @Environment(AppServices.self) private var services

    var body: some View {
        HStack(spacing: 12) {
            if let download {
                shuffle
                DownloadButton(target: download.target, name: download.name).font(.system(size: 20)).modifier(RoundButton())
                    .disabled(songs.isEmpty)
                Spacer()
            } else {
                ListLength(songs: songs)
                Spacer()
                shuffle
            }
            let sign = services.sign(ofPage: songs, album: album, playlist: playlist)
            Button { services.press(page: songs, album: album, playlist: playlist) } label: { PlayDisc(size: .page, sign: sign) }
                .accessibilityLabel(sign.word)
                .disabled(songs.isEmpty && !services.holds(page: songs, album: album, playlist: playlist))
        }
        // Without it, a row of a list is one button.
        .buttonStyle(.borderless)
        .listRowSeparator(.hidden)
    }

    private var shuffle: some View {
        Button { services.play(songs, shuffled: true, playlist: playlist) } label: {
            Image(systemName: "shuffle").font(.system(size: 18, weight: .medium))
        }
        .modifier(RoundButton())
        .accessibilityLabel("Shuffle")
        .disabled(songs.isEmpty)
    }
}

struct RoundButton: ViewModifier {
    func body(content: Content) -> some View {
        content.foregroundStyle(Palette.text).frame(width: 48, height: 48).background(Palette.surfaceHigh, in: .circle)
    }
}

private struct ListLength: View {
    let songs: [FfiTrack]

    var body: some View {
        Text(listLength(count: songs.count, seconds: songs.reduce(0) { $0 + $1.durationSecs }))
            .role(.mono).foregroundStyle(Palette.textSecondary)
    }
}

extension View {
    /// In the bar at the top.
    fileprivate func queueMenu(
        _ songs: [FfiTrack], name: String, sorted list: SortedList? = nil, of playlist: FfiPlaylist? = nil, delete: (() -> Void)? = nil
    ) -> some View {
        pageActions {
            ActionMenu("More", systemImage: "ellipsis") {
                if !songs.isEmpty {
                    QueueActions(songs: songs)
                    AddToPlaylistButton(songs: songs, name: name)
                    if let list { SortOptions(list: list) }
                }
                PlaylistActions(playlist: playlist)
                if let delete { DeleteButton(ask: delete) }
            }
        }
    }
}

private struct PageHeader: View {
    let title: String
    let subtitle: String?
    let coverID: String?
    let icon: String
    let songs: [FfiTrack]
    var mix: FfiPlaylist?

    var body: some View {
        VStack(spacing: 6) {
            CoverView(id: coverID, side: 220, icon: icon).padding(.bottom, 8)
            if let mix, let tag = mixTag(mix) {
                let style = mixStyle(mix.slug ?? "")
                Tag(text: tag, color: style.tag, fill: style.tagFill).accessibilityLabel(tag.capitalized)
            }
            Text(title).role(.titleLarge).foregroundStyle(Palette.text)
            if let subtitle, !subtitle.isEmpty { Text(subtitle).role(.body).foregroundStyle(Palette.textSecondary) }
            ListLength(songs: songs)
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .listRowSeparator(.hidden)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

struct AlbumScreen: View {
    let id: String
    @Environment(AppServices.self) private var services

    var body: some View {
        Loaded(
            emptyText: "This Album Is No Longer in Your Library", emptyIcon: "square.stack",
            load: { try await services.library.album(id: id) }, isEmpty: { $0 == nil }
        ) { found in
            if let found {
                PlainList {
                    PageHeader(
                        title: found.album.name, subtitle: subtitle(found.album), coverID: found.album.coverArtId,
                        icon: "square.stack", songs: found.songs)
                    PlayRow(songs: found.songs, album: found.album, download: (.album(id: found.album.id), found.album.name))
                    let discs = Dictionary(grouping: found.songs) { $0.discNumber ?? 1 }.sorted { $0.key < $1.key }
                    ForEach(discs, id: \.key) { disc in
                        Section {
                            SongRows(
                                songs: disc.value, showsNumbers: true, whole: found.songs,
                                start: found.songs.count { ($0.discNumber ?? 1) < disc.key })
                        } header: {
                            if discs.count > 1 { ListHeading("Disc \(disc.key)") }
                        }
                    }
                }
                .queueMenu(
                    found.songs, name: found.album.name,
                    delete: services.deleting.isPossible ? { services.deleting.ask(found.album) } : nil)
            }
        }
        .pageTop("")
    }

    private func subtitle(_ album: FfiAlbum) -> String {
        [album.artistName, album.year.flatMap { $0 > 0 ? "\($0)" : nil }].compactMap { $0 }.joined(separator: " · ")
    }
}

struct ArtistScreen: View {
    let id: String
    let albumID: String?
    @Environment(AppServices.self) private var services
    @State private var name = ""

    var body: some View {
        Loaded(
            emptyText: "This Artist Is No Longer in Your Library", emptyIcon: "music.mic",
            load: { try await services.library.artist(id: id, albumID: albumID) }, isEmpty: { $0 == nil }
        ) { found in
            if let found {
                AlbumGrid(albums: found.albums).onAppear { name = found.artist.name }
                    .pageActions {
                        ActionMenu("More", systemImage: "ellipsis") {
                            StartRadioButton { services.startRadio(from: found.artist) }
                        }
                    }
            }
        }
        .pageTop(name)
    }
}

struct PlaylistScreen: View {
    let id: String
    let name: String
    @Environment(AppServices.self) private var services
    /// The header has the name, too.
    @State private var hasHeader = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Loaded(
            emptyText: "This Playlist Is No Longer in Your Library", emptyIcon: "music.note.list",
            order: services.choices.chosen(for: .playlist(id: id, isMix: false)),
            load: { try await services.library.playlist(id: id) }, isEmpty: { $0.playlist == nil && $0.songs.isEmpty }
        ) { playlist, songs in
            PlainList {
                PageHeader(
                    title: playlist?.name ?? name, subtitle: shownComment(playlist?.comment), coverID: playlist?.coverArtId,
                    icon: "music.note.list", songs: songs, mix: playlist)
                // Songs that are gone from here can still be in the player.
                if !songs.isEmpty || services.holds(page: songs, playlist: id) {
                    PlayRow(songs: songs, playlist: id, download: (.playlist(id: id), playlist?.name ?? name))
                }
                if songs.isEmpty {
                    Text(services.playlists.canEdit(playlist) ? "Press a song for a while, then choose Add to Playlist." : "There are no songs yet.")
                        .role(.body).foregroundStyle(Palette.textSecondary).multilineTextAlignment(.center)
                        .frame(maxWidth: .infinity).listRowSeparator(.hidden)
                } else {
                    SongRows(songs: songs, playlist: id, remove: services.playlists.canEdit(playlist) ? { remove(at: $0, of: songs) } : nil)
                }
            }
            .queueMenu(songs, name: playlist?.name ?? name, sorted: .playlist(id: id, isMix: playlist?.isMix ?? false), of: playlist)
            .onAppear { hasHeader = true }
            .onDisappear { hasHeader = false }
        }
        .pageTop(hasHeader ? "" : name)
        .task { await services.playlists.lookUpVisibility() }
        .onChange(of: services.library.deletedPlaylists.contains(id)) { if $1 { dismiss() } }
    }

    private func remove(at index: Int, of songs: [FfiTrack]) {
        let order = services.choices.order(of: .playlist(id: id, isMix: false))
        services.remove(songs[index], occurrence: occurrence(at: index, in: songs.map(\.id), sorted: order), from: id)
    }
}
