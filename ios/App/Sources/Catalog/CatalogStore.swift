import Foundation
import Observation
import SoulbeetCore

enum SearchTab: CaseIterable {
    case all, tracks, albums, artists

    /// Nil for all of them.
    var kind: FfiCatalogSection? {
        switch self {
        case .all: nil
        case .tracks: .tracks
        case .albums: .albums
        case .artists: .artists
        }
    }
}

/// Searches the library and the online catalog for the same words.
@MainActor
@Observable
final class CatalogStore {
    /// What stands in the place of the catalog's rows.
    struct Notice: Equatable {
        let end: FfiCatalogEnd
        /// The next answer is on its way.
        let isAsking: Bool
        let isAskingMusicBrainz: Bool
    }

    struct Rows<Song, Album, Artist> {
        var artists: [Artist] = []
        var songs: [Song] = []
        var albums: [Album] = []
        var isEmpty: Bool { artists.isEmpty && songs.isEmpty && albums.isEmpty }

        static func += (rows: inout Self, more: Self) {
            rows.artists += more.artists
            rows.songs += more.songs
            rows.albums += more.albums
        }
    }

    /// What stands under one heading: rows of one kind, and below them the place where more may come.
    struct Part: Identifiable {
        typealias Rows = CatalogStore.Rows<FfiOnlineTrackMatch, FfiOnlineAlbumMatch, FfiOnlineArtistMatch>

        let kind: FfiCatalogSection
        /// The place of its first row among all of that kind.
        let start: Int
        var rows = Rows()
        var isPending = false
        var id: String { "\(kind) \(start)" }
    }

    private struct Ask: Equatable {
        let words: String
        /// Nil leaves the choice to the server.
        var provider: String?
    }

    nonisolated static let musicBrainz = "musicbrainz"
    private static let limit: UInt32 = 20

    var words = ""
    var tab = SearchTab.all
    /// Nil until the library answered.
    private(set) var library: FfiSearchResults?
    private(set) var found: FfiRemoteCatalogResults?
    /// How the rows of `found` stand under All.
    private var blocks: [CatalogBlock] = []
    private(set) var owned = OwnedMusic()
    var isAsking: Bool { running != nil }
    @ObservationIgnored var tell: (String) -> Void = { _ in }

    /// The last question that something is shown for.
    private var ask: Ask?
    private var running: Ask?
    private var miss: FfiCatalogEnd?
    /// The first part of what runs is shown.
    private var isPartlyThere = false
    private var librarySearch: Task<Void, Never>?
    private var catalogSearch: Task<Void, Never>?
    private var showingParts: Task<Void, Never>?

    private let store: LibraryStore
    private let connection: Connection
    private let core: () -> (any SessionCore)?

    init(library: LibraryStore, connection: Connection, core: @escaping () -> (any SessionCore)?) {
        store = library
        self.connection = connection
        self.core = core
    }

    // MARK: Asking

    /// Call when the words, the library or Offline Only changed. The catalog is asked only for other words.
    func search() {
        let words = trimmed
        guard !words.isEmpty else { return clear() }
        if let library, !areAlike(library.query, words) { self.library = nil }
        librarySearch?.cancel()
        librarySearch = Task { [store] in
            do { try await Task.sleep(for: .milliseconds(120)) } catch { return }
            let new = try? await store.search(words)
            if !Task.isCancelled { library = new ?? .empty(words) }
        }
        guard !connection.settings.isOfflineOnly else { return clearCatalog() }
        guard (running ?? ask)?.words != words else { return }
        if let found, !areAlike(found.query, words) { self.found = nil }
        miss = nil
        ask = nil
        send(Ask(words: words), after: .milliseconds(250))
    }

    func searchMusicBrainz() {
        let new = Ask(words: trimmed, provider: Self.musicBrainz)
        guard !new.words.isEmpty, !connection.settings.isOfflineOnly, running != new else { return }
        if ask?.words != new.words {
            found = nil
            miss = nil
            ask = nil
        }
        send(new)
    }

    /// Asks the usual catalog again, after MusicBrainz was asked.
    func searchCatalog() {
        guard !trimmed.isEmpty, !connection.settings.isOfflineOnly else { return }
        send(Ask(words: trimmed))
    }

    /// For an artist the catalog has no page of.
    func find(artist name: String) {
        words = name.trimmingCharacters(in: .whitespacesAndNewlines)
        tab = .artists
        search()
    }

    func tryAgain() {
        guard let ask, running == nil, !connection.settings.isOfflineOnly else { return }
        send(ask)
    }

    private var trimmed: String { words.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// While somebody types, what was found for the last letters stays.
    private func areAlike(_ old: String, _ new: String) -> Bool {
        let (old, new) = (old.lowercased(), new.lowercased())
        return old.hasPrefix(new) || new.hasPrefix(old)
    }

    private func send(_ new: Ask, after delay: Duration = .zero) {
        stopAsking()
        running = new
        let (parts, line) = AsyncStream.makeStream(of: FfiRemoteCatalogResults.self)
        showingParts = Task {
            for await part in parts {
                await libraryAnswered()
                guard !Task.isCancelled else { return }
                show(part, of: new)
                isPartlyThere = true
            }
        }
        catalogSearch = Task {
            do { try await Task.sleep(for: delay) } catch { return }
            guard let core = core() else { return running = nil }
            let answer: Result<FfiRemoteCatalogResults, any Error>
            do {
                answer = .success(try await core.searchRemote(query: new.words, provider: new.provider, limit: Self.limit, more: Parts(line: line)))
            } catch {
                answer = .failure(error)
            }
            await libraryAnswered()
            guard !Task.isCancelled else { return }
            stopAsking()
            switch answer {
            case .success(let results): show(results, of: new)
            case .failure(let error): missed(new, error)
            }
        }
    }

    /// A part that comes too late finds its task cancelled.
    private func stopAsking() {
        catalogSearch?.cancel()
        showingParts?.cancel()
        running = nil
        isPartlyThere = false
    }

    private func show(_ results: FfiRemoteCatalogResults, of new: Ask) {
        blocks = arranged(below: found != nil && ask == new ? blocks : []) { kind in
            kind == .artists ? min(results.artists.count, 6) : results.count(of: kind)
        }
        ask = new
        found = results
        miss = nil
    }

    private func missed(_ missed: Ask, _ error: any Error) {
        // Another way out of it failed, so what was there before still says more.
        if let ask, ask != missed {
            return tell("MusicBrainz did not answer. Try again.")
        }
        ask = missed
        found = nil
        miss = Miss(error, words: missed.words, wasMusicBrainz: missed.provider != nil).end
    }

    /// The library stands above the catalog, and would push it down if it came later.
    private func libraryAnswered() async {
        for _ in 0..<75 where library == nil && !Task.isCancelled { try? await Task.sleep(for: .milliseconds(20)) }
    }

    private func clear() {
        librarySearch?.cancel()
        library = nil
        clearCatalog()
    }

    private func clearCatalog() {
        stopAsking()
        found = nil
        miss = nil
        ask = nil
    }

    func close() {
        words = ""
        tab = .all
        owned = OwnedMusic()
        clear()
    }

    // MARK: Pages

    /// Why a page or a search has nothing.
    struct Miss: Error {
        let end: FfiCatalogEnd

        init(_ error: any Error, words: String, wasMusicBrainz: Bool = false) {
            if case FfiCatalogMiss.Missed(let end)? = error as? FfiCatalogMiss {
                self.end = end
            } else {
                end = FfiCatalogEnd(
                    why: .failed, offersMusicbrainz: false, wasMusicbrainz: wasMusicBrainz, offersAll: false, words: words)
            }
        }
    }

    /// `show` gets the page while more albums are looked up.
    func artist(
        id: String, name: String, show: @escaping @MainActor (FfiRemoteArtistDetail) -> Void = { _ in }
    ) async -> Result<FfiRemoteArtistDetail, Miss> {
        let (parts, line) = AsyncStream.makeStream(of: FfiRemoteArtistDetail.self)
        let showing = Task {
            for await part in parts {
                guard !Task.isCancelled else { return }
                show(part)
            }
        }
        defer { showing.cancel() }
        return await page(name) {
            try await $0.getRemoteArtist(artistId: id, name: name.unlessBlank, more: ArtistParts(line: line))
        }
    }

    func album(_ known: FfiOnlineAlbumMatch) async -> Result<FfiRemoteAlbumDetail, Miss> {
        await page(known.title) { core in
            var page = try await core.getRemoteAlbum(albumId: known.id, title: known.title)
            // Without it, one song in the library would count as the album.
            if page.album.trackCount ?? 0 == 0 { page.album.trackCount = UInt32(page.tracks.count) }
            page.album.coverUrl = page.album.coverUrl?.unlessBlank ?? known.coverUrl
            page.album.releaseGroupMbid = page.album.releaseGroupMbid ?? known.releaseGroupMbid
            return page
        }
    }

    private func page<Page: Sendable>(
        _ words: String, _ read: (any SessionCore) async throws -> Page
    ) async -> Result<Page, Miss> {
        do {
            guard !connection.settings.isOfflineOnly, let core = core() else { throw FfiError.Offline(detail: "") }
            return .success(try await read(core))
        } catch {
            return .failure(Miss(error, words: words))
        }
    }

    // MARK: What the library has

    /// Call after a sync, and when a song came or went.
    func refreshOwned() async {
        guard let core = core() else { return }
        let songs = (try? await store.songs(by: ListOrder(key: .title))) ?? []
        let albums = (try? await store.albums()) ?? []
        let new = await Task.detached(priority: .utility) { OwnedMusic(songs: songs, albums: albums) }.value
        // Another account may have come meanwhile.
        if core === self.core() { owned = new }
    }

    // MARK: What the page shows

    /// The words that the rows were found for. Nil while others are on their way.
    var settledWords: String? { found != nil && ask?.words == trimmed ? ask?.words : nil }

    /// Under All, only the first of each kind.
    var inLibrary: Rows<FfiTrack, FfiAlbum, FfiArtist> {
        guard let library else { return Rows() }
        let isAll = tab == .all
        return Rows(
            artists: shows(.artists) ? Array(library.localArtists.prefix(isAll ? 6 : 25)) : [],
            songs: shows(.tracks) ? Array(library.localTracks.prefix(isAll ? 10 : 30)) : [],
            albums: shows(.albums) ? Array(library.localAlbums.prefix(isAll ? 6 : 25)) : [])
    }

    /// The catalog from the top of the page, without what stands above already as part of the library.
    /// What is still looked up has its place below all rows.
    var parts: [Part] {
        guard let found else { return [] }
        let above = inLibrary
        let songs = Set(above.songs.map(\.id))
        let albums = Set(above.albums.map(\.id))
        var parts: [Part] = []
        for block in tab.kind.map({ [CatalogBlock(kind: $0, places: 0..<found.count(of: $0))] }) ?? blocks {
            var rows = Part.Rows()
            switch block.kind {
            case .artists: rows.artists += found.artists[block.places]
            case .tracks: rows.songs += found.tracks[block.places].filter { !songs.contains(owned.song($0)?.id ?? "") }
            case .albums:
                rows.albums += found.albums[block.places].filter {
                    !(owned.hasWhole($0) && albums.contains(owned.album($0)?.id ?? ""))
                }
            }
            if rows.isEmpty { continue }
            if let last = parts.indices.last, parts[last].kind == block.kind {
                parts[last].rows += rows
            } else {
                parts.append(Part(kind: block.kind, start: block.places.lowerBound, rows: rows))
            }
        }
        for kind in pending {
            if let last = parts.indices.last, parts[last].kind == kind {
                parts[last].isPending = true
            } else {
                parts.append(Part(kind: kind, start: found.count(of: kind), isPending: true))
            }
        }
        return parts
    }

    var hasRows: Bool { parts.contains { !$0.rows.isEmpty } }

    private func shows(_ kind: FfiCatalogSection) -> Bool { tab.kind == nil || tab.kind == kind }

    /// Why there are no rows. Nil while there are, or before the first answer.
    var notice: Notice? {
        // Other words are on their way.
        guard let ask else { return nil }
        let under = found.map { results in
            switch tab {
            case .all: results.tabs.all
            case .tracks: results.tabs.tracks
            case .albums: results.tabs.albums
            case .artists: results.tabs.artists
            }
        }
        guard let end = miss ?? (hasRows ? under?.end : under?.endWhenOwned ?? under?.end) else { return nil }
        return Notice(end: end, isAsking: isAsking && !isPartlyThere, isAskingMusicBrainz: isAsking && running != ask)
    }

    /// The kinds that are still looked up, in the order in which they are asked for.
    var pending: [FfiCatalogSection] { isAsking ? found?.pending.filter(shows) ?? [] : [] }

    /// The kinds that are missing beside the rows. Told once no more rows come above it.
    var gap: FfiCatalogGap? { tab == .all && miss == nil && ask != nil && !isPartlyThere ? found?.tabs.gap : nil }

    /// Below the rows. Without rows, the notice offers it.
    var offersMusicBrainz: Bool {
        hasRows && notice == nil && ask != nil && !isPartlyThere && found?.provider.lowercased() != Self.musicBrainz
    }
}

/// The core calls it from threads of its own. The line keeps the order.
private final class Parts: CatalogSearchListener {
    private let line: AsyncStream<FfiRemoteCatalogResults>.Continuation

    init(line: AsyncStream<FfiRemoteCatalogResults>.Continuation) { self.line = line }

    func onPart(found: FfiRemoteCatalogResults) { line.yield(found) }
}

private final class ArtistParts: CatalogArtistListener {
    private let line: AsyncStream<FfiRemoteArtistDetail>.Continuation

    init(line: AsyncStream<FfiRemoteArtistDetail>.Continuation) { self.line = line }

    func onPart(found: FfiRemoteArtistDetail) { line.yield(found) }
}
