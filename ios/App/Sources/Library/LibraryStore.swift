import Foundation
import Observation
import SoulbeetCore

/// Reads the copy of the library on this phone. Nothing here needs a connection.
@MainActor
@Observable
final class LibraryStore {
    static let pageSize = 500
    /// Goes up with every change made on this phone, so that the lists load again. A sync has its own sign.
    private(set) var version = 0
    /// Songs that are about to be dropped. They are left out of every list.
    var hidden: Set<String> = [] { didSet { if hidden != oldValue { changed() } } }
    /// Albums of which every song is about to be deleted, or is gone.
    var hiddenAlbums: Set<String> = [] { didSet { if hiddenAlbums != oldValue { changed() } } }
    /// They stay in the copy on this phone until the next sync.
    var deletedPlaylists: Set<String> = [] { didSet { if deletedPlaylists != oldValue { changed() } } }
    private let choices: ListChoices
    private let core: () -> (any SessionCore)?

    init(choices: ListChoices = ListChoices { nil }, core: @escaping () -> (any SessionCore)?) {
        self.choices = choices
        self.core = core
    }

    func changed() { version += 1 }
    private func shown(_ songs: [FfiTrack]) -> [FfiTrack] { hidden.isEmpty ? songs : songs.filter { !hidden.contains($0.id) } }
    private func shown(_ albums: [FfiAlbum]) -> [FfiAlbum] {
        hiddenAlbums.isEmpty ? albums : albums.filter { !hiddenAlbums.contains($0.id) }
    }

    func albums() async throws -> [FfiAlbum] { shown(try await core()?.listAlbums(artistId: nil) ?? []) }
    func albums(by order: ListOrder) async throws -> [FfiAlbum] {
        let albums = try await albums()
        return await sortedAside(order.key == .recentlyAdded ? newestFirst(albums) : albums, by: order)
    }
    /// The dates are written so that their text sorts by time. Without one, an album comes last.
    private func newestFirst(_ albums: [FfiAlbum]) -> [FfiAlbum] { albums.sorted { ($0.createdAt ?? "") > ($1.createdAt ?? "") } }
    func stats() async throws -> FfiLibraryInsights { try await core()?.libraryInsights() ?? .empty }
    func artists() async throws -> [FfiArtist] { try await core()?.listArtists() ?? [] }
    /// Those without a cover, such as mixes, get the one of their first song.
    func playlists() async throws -> [FfiPlaylist] {
        guard let core = core() else { return [] }
        var playlists = try await core.listPlaylists().filter { !deletedPlaylists.contains($0.id) }
        for index in playlists.indices where playlists[index].coverArtId == nil && playlists[index].songCount > 0 {
            let songs = try await core.listTracksByPlaylist(playlistId: playlists[index].id)
            playlists[index].coverArtId = songs.lazy.compactMap(\.coverArtId).first
        }
        return playlists
    }
    func favorites() async throws -> [FfiTrack] { shown(try await core()?.listStarredTracks() ?? []) }

    /// All of them. The core sorts, because only it knows when a song was added.
    func songs(by order: ListOrder) async throws -> [FfiTrack] {
        guard let core = core() else { return [] }
        let sort: FfiTrackSort =
            switch order.key {
            case .artist: .artist
            case .album: .album
            case .recentlyAdded, .recentlyDownloaded: .recentlyAdded
            case .plays: .playCount
            case .rating: .rating
            case .year: .year
            case .duration: .duration
            case .title, .custom: .title
            }
        var songs: [FfiTrack] = []
        while true {
            let page = try await core.listTracks(
                query: nil, sort: sort, ascending: order.isAscending, offlineOnly: false, starredOnly: false,
                limit: UInt32(Self.pageSize), offset: UInt32(songs.count))
            songs += page.tracks
            if page.tracks.isEmpty || songs.count >= page.totalCount { break }
        }
        // Those without stars come last in both directions.
        if order.key == .rating, order.isReversed { songs = songs.filter { $0.userRating > 0 } + songs.filter { $0.userRating <= 0 } }
        return shown(songs)
    }

    func album(id: String) async throws -> (album: FfiAlbum, songs: [FfiTrack])? {
        guard !hiddenAlbums.contains(id), let core = core(), let album = try await core.getAlbum(albumId: id) else { return nil }
        return (album, shown(try await core.listTracksByAlbum(albumId: id)))
    }

    /// Navidrome has pages only for the artists of albums. For the others, this is the artist of the album.
    func artist(id: String, albumID: String?) async throws -> (artist: FfiArtist, albums: [FfiAlbum])? {
        guard let core = core() else { return nil }
        var artist = try await core.getArtist(artistId: id)
        if artist == nil, let albumID, let owner = try await core.getAlbum(albumId: albumID)?.artistId {
            artist = try await core.getArtist(artistId: owner)
        }
        guard let artist else { return nil }
        return (artist, shown(try await core.listAlbums(artistId: artist.id)))
    }

    func playlist(id: String) async throws -> (playlist: FfiPlaylist?, songs: [FfiTrack]) {
        let playlist = try await playlists().first { $0.id == id }
        return (playlist, try await songs(ofPlaylist: id, isMix: playlist?.isMix ?? false))
    }

    /// In the order the user chose for this playlist.
    func songs(ofPlaylist id: String) async throws -> [FfiTrack] {
        let playlist = try await core()?.listPlaylists().first { $0.id == id }
        return try await songs(ofPlaylist: id, isMix: playlist?.isMix ?? false)
    }

    /// As the server has it, whatever the list on the screen is sorted by.
    func order(ofPlaylist id: String) async -> [String] {
        ((try? await core()?.listTracksByPlaylist(playlistId: id)) ?? []).map(\.id)
    }

    private func songs(ofPlaylist id: String, isMix: Bool) async throws -> [FfiTrack] {
        let songs = shown(try await songs(in: .playlist(id: id)))
        return await sortedAside(songs, by: choices.order(of: .playlist(id: id, isMix: isMix)), given: .oldestFirst)
    }

    // MARK: Home

    func home() async throws -> HomeContent {
        guard let core = core() else { return HomeContent() }
        let albums = try await albums()
        let newest = newestFirst(albums)
        return HomeContent(
            tiles: Array(try await core.resumeTiles().filter { $0.playlist || !hiddenAlbums.contains($0.collectionId) }.prefix(6)), albums: Array(newest.prefix(12)),
            mixes: MixSections(try await playlists()))
    }

    func songs(of tile: FfiResumeTile) async throws -> [FfiTrack] {
        if tile.playlist { return try await songs(ofPlaylist: tile.collectionId) }
        return shown(try await songs(in: .album(id: tile.collectionId)))
    }

    /// Also the hidden ones, because they may come back. A playlist is in the server's order here.
    func songs(in target: FfiPinTarget) async throws -> [FfiTrack] {
        switch target {
        case .track(let id): try await songs(ids: [id])
        case .album(let id): try await core()?.listTracksByAlbum(albumId: id) ?? []
        case .playlist(let id): try await core()?.listTracksByPlaylist(playlistId: id) ?? []
        case .starred: try await core()?.listStarredTracks() ?? []
        case .weeklyRadar: try await songs(ofMixes: { $0.kind == "discovery" })
        case .seasonalPack(let slug): try await songs(ofMixes: { $0.kind == "seasonal" && $0.slug == slug })
        // Without one from the server, the core makes one that only it knows.
        case .driveMix:
            try await songs(ofMixes: {
                $0.offlinePriority || ["drive", "drive_mix", "drive-mix"].contains(($0.slug ?? "").trimmingCharacters(in: .whitespaces).lowercased())
            })
        case .artist: []
        }
    }

    /// The same playlists as the core looks for.
    private func songs(ofMixes isMeant: (FfiPlaylist) -> Bool) async throws -> [FfiTrack] {
        var songs: [FfiTrack] = []
        for mix in try await playlists() where isMeant(mix) { songs += try await self.songs(in: .playlist(id: mix.id)) }
        return songs
    }

    /// What the user keeps on this phone. The last one comes first.
    struct Kept {
        var albums: [FfiAlbum] = []
        var playlists: [FfiPlaylist] = []
        /// Only those kept by themselves.
        var songs: [FfiTrack] = []
        var isEmpty: Bool { albums.isEmpty && playlists.isEmpty && songs.isEmpty }

        func sorted(by order: ListOrder) -> Kept {
            Kept(
                albums: Soulbeet.sorted(albums, by: order), playlists: Soulbeet.sorted(playlists, by: order),
                songs: Soulbeet.sorted(songs, by: order, given: .newestFirst))
        }
    }

    func downloaded() async throws -> Kept {
        guard let core = core() else { return Kept() }
        let targets = try await core.listPinnedTargets().map(\.target)
        let playlists = try await playlists()
        var kept = Kept()
        var songIDs: [String] = []
        for target in targets {
            switch target {
            case .album(let id): if let album = try await core.getAlbum(albumId: id) { kept.albums += shown([album]) }
            case .playlist(let id): kept.playlists += playlists.filter { $0.id == id }
            case .track(let id): songIDs.append(id)
            default: break
            }
        }
        kept.songs = shown(try await songs(ids: songIDs))
        return kept
    }

    /// In the order given. Songs that are no longer in the library are left out.
    func songs(ids: [String]) async throws -> [FfiTrack] {
        let found = try await core()?.getTracksByIds(ids: ids) ?? []
        let songs = Dictionary(found.map { ($0.id, $0) }) { first, _ in first }
        return ids.compactMap { songs[$0] }
    }

    func search(_ text: String) async throws -> FfiSearchResults {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, let core = core() else { return .empty(text) }
        var found = try await core.searchLocal(query: text, limit: 50)
        found.localTracks = shown(found.localTracks)
        found.localAlbums = shown(found.localAlbums)
        return found
    }

    func hasSongs() async -> Bool { (try? await core()?.libraryStats().trackCount) ?? 0 > 0 }
}

extension FfiSearchResults {
    var isEmpty: Bool { localTracks.isEmpty && localAlbums.isEmpty && localArtists.isEmpty }

    static func empty(_ query: String) -> FfiSearchResults {
        FfiSearchResults(
            query: query, offlineOnly: false, elapsedMs: 0, localTracks: [], localAlbums: [], localArtists: [],
            onlineTracks: [], onlineAlbums: [], onlineArtists: [], remoteProvider: nil, remoteFallbackUsed: false)
    }
}

struct HomeContent {
    var tiles: [FfiResumeTile] = []
    var albums: [FfiAlbum] = []
    var mixes = MixSections()
    var playlists: [FfiPlaylist] { Array(mixes.others.prefix(12)) }
    var isEmpty: Bool { tiles.isEmpty && albums.isEmpty && mixes == MixSections() }
}

/// Where a Jump Back In tile goes on. The list may have changed since, so the place counts only for the same song.
func start(of tile: FfiResumeTile, in ids: [String]) -> (index: Int, seconds: Double) {
    let index = Int(tile.index)
    let isSamePlace = ids.indices.contains(index) && ids[index] == tile.songId
    guard let found = isSamePlace ? index : ids.firstIndex(of: tile.songId) else { return (0, 0) }
    if tile.finishing { return (found + 1 < ids.count ? found + 1 : 0, 0) }
    return (found, Double(tile.positionMs) / 1000)
}
