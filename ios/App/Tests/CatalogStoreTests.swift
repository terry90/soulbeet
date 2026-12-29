import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

extension FfiCatalogEnd {
    static func fake(_ why: FfiCatalogWhy, musicBrainz: Bool = false, words: String = "tide") -> FfiCatalogEnd {
        FfiCatalogEnd(why: why, offersMusicbrainz: musicBrainz, wasMusicbrainz: false, offersAll: false, words: words)
    }
}

extension FfiRemoteCatalogResults {
    static func fake(
        _ words: String, songs: [String] = [], albums: [String] = [], artists: [String] = [], provider: String = "deezer",
        end: FfiCatalogEnd? = nil, endWhenOwned: FfiCatalogEnd? = .fake(.allOwned), gap: FfiCatalogGap? = nil
    ) -> FfiRemoteCatalogResults {
        let tab = FfiCatalogTab(end: end, endWhenOwned: endWhenOwned)
        return FfiRemoteCatalogResults(
            query: words, provider: provider, fallbackUsed: false, tracks: songs.map { .fake($0) },
            albums: albums.map { .fake($0) }, artists: artists.map { .fake($0) },
            tabs: FfiCatalogTabs(all: tab, tracks: tab, albums: tab, artists: tab, gap: gap))
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct CatalogStoreTests {
    private let core = FakeCore()
    private let connection = Connection()

    private func makeStore() -> CatalogStore {
        CatalogStore(library: LibraryStore { core }, connection: connection) { core }
    }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<400 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(core.journal.all)", sourceLocation: line)
    }

    private func search(_ store: CatalogStore, _ words: String) {
        store.words = words
        store.search()
    }

    private var asked: [String] { core.journal.all.filter { $0.hasPrefix("catalog") } }

    @Test func searchesBoth() async throws {
        core.answers.songs = [.fake("1")]
        core.answers.listsSongs = true
        core.answers.catalog["song"] = .fake("song", songs: ["Tide"], albums: ["Morning"], artists: ["Harbor"])
        let store = makeStore()
        search(store, " song ")
        #expect(store.isAsking)
        try await eventually { !store.isAsking }
        #expect(store.inLibrary.songs.map(\.id) == ["1"])
        #expect(store.inCatalog.songs.map(\.title) == ["Tide"] && store.inCatalog.albums.map(\.title) == ["Morning"])
        #expect(store.inCatalog.artists.map(\.name) == ["Harbor"] && store.found?.provider == "deezer")
        #expect(asked == ["catalog song"])
    }

    @Test func typingAsksOnlyForTheLastWords() async throws {
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        let store = makeStore()
        for words in ["t", "ti", "tid", "tide"] { search(store, words) }
        try await eventually { !store.isAsking }
        #expect(asked == ["catalog tide"] && store.inCatalog.songs.count == 1)
    }

    @Test func throwsAwayTheAnswerForOldWords() async throws {
        core.answers.catalog["old"] = .fake("old", songs: ["Old"])
        core.answers.catalog["new"] = .fake("new", songs: ["New"])
        core.answers.catalogDelays["old"] = 400
        let store = makeStore()
        search(store, "old")
        try await eventually { asked.count == 1 }
        search(store, "new")
        try await eventually { !store.isAsking }
        try await Task.sleep(for: .milliseconds(450))
        #expect(store.inCatalog.songs.map(\.title) == ["New"])
    }

    /// Coming back to the page or a sync searches the library again, not the catalog.
    @Test func theSameWordsAreAskedOnce() async throws {
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        let store = makeStore()
        search(store, "tide")
        try await eventually { !store.isAsking }
        store.search()
        try await eventually { core.journal.all.filter { $0 == "search tide" }.count == 2 }
        #expect(asked.count == 1 && store.inCatalog.songs.count == 1 && !store.isAsking)
    }

    @Test func leavesOutWhatTheLibraryHas() async throws {
        var mine = FfiTrack.fake("1")
        mine.title = "Tide"
        core.answers.songs = [mine]
        core.answers.listsSongs = true
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide", "Tide (Live)"])
        let store = makeStore()
        await store.refreshOwned()
        search(store, "tide")
        try await eventually { !store.isAsking }
        #expect(store.inCatalog.songs.map(\.title) == ["Tide (Live)"] && store.notice == nil)
    }

    @Test func saysWhenTheLibraryHasEverything() async throws {
        var mine = FfiTrack.fake("1")
        mine.title = "Tide"
        core.answers.songs = [mine]
        core.answers.listsSongs = true
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        let store = makeStore()
        await store.refreshOwned()
        search(store, "tide")
        try await eventually { !store.isAsking }
        #expect(store.notice?.end.why == .allOwned)
    }

    @Test func eachTabShowsItsKind() async throws {
        core.answers.catalog["x"] = .fake("x", songs: ["S"], albums: ["A"], artists: ["B"])
        let store = makeStore()
        search(store, "x")
        try await eventually { !store.isAsking }
        store.tab = .albums
        #expect(store.inCatalog.songs.isEmpty && store.inCatalog.albums.count == 1 && store.inCatalog.artists.isEmpty)
        store.tab = .tracks
        #expect(store.inCatalog.songs.count == 1 && store.inCatalog.albums.isEmpty)
    }

    @Test func asksMusicBrainzOnlyOnAPress() async throws {
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        core.answers.catalog["tide musicbrainz"] = .fake("tide", songs: ["Rare"], provider: "musicbrainz")
        let store = makeStore()
        search(store, "tide")
        try await eventually { !store.isAsking }
        #expect(store.offersMusicBrainz && asked == ["catalog tide"])
        store.searchMusicBrainz()
        // What was found stays until the answer is there.
        #expect(store.isAsking && store.inCatalog.songs.map(\.title) == ["Tide"])
        store.searchMusicBrainz()
        try await eventually { !store.isAsking }
        #expect(store.inCatalog.songs.map(\.title) == ["Rare"] && !store.offersMusicBrainz)
        #expect(asked == ["catalog tide", "catalog tide musicbrainz"])
    }

    @Test func musicBrainzWithoutAnAnswerKeepsWhatWasFound() async throws {
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        let store = makeStore()
        var said: [String] = []
        store.tell = { said.append($0) }
        search(store, "tide")
        try await eventually { !store.isAsking }
        store.searchMusicBrainz()
        try await eventually { !store.isAsking }
        #expect(store.inCatalog.songs.count == 1 && store.notice == nil && said == ["MusicBrainz did not answer. Try again."])
    }

    /// Before the wait of the typing is over.
    @Test func musicBrainzCanBeAskedFirst() async throws {
        core.answers.catalog["tide musicbrainz"] = .fake("tide", songs: ["Rare"], provider: "musicbrainz")
        let store = makeStore()
        store.words = "tide"
        store.searchMusicBrainz()
        store.search()
        try await eventually { !store.isAsking }
        #expect(asked == ["catalog tide musicbrainz"] && store.inCatalog.songs.map(\.title) == ["Rare"])
    }

    @Test func keepsTheReasonWhileTryingAgain() async throws {
        core.answers.catalogErrors["tide"] = FfiCatalogMiss.Missed(end: .fake(.timedOut, musicBrainz: true))
        let store = makeStore()
        search(store, "tide")
        try await eventually { !store.isAsking }
        #expect(store.notice?.end.why == .timedOut && store.notice?.isAsking == false)
        core.answers.catalogErrors = [:]
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        store.tryAgain()
        #expect(store.notice?.end.why == .timedOut && store.notice?.isAsking == true)
        try await eventually { !store.isAsking }
        #expect(store.notice == nil && store.inCatalog.songs.count == 1)
    }

    @Test func anUnknownErrorCountsAsNoAnswer() async throws {
        let store = makeStore()
        search(store, "tide")
        try await eventually { !store.isAsking }
        #expect(store.notice?.end.why == .failed && store.notice?.end.words == "tide")
    }

    @Test func theUsualCatalogCanBeAskedAgain() async throws {
        core.answers.catalog["tide musicbrainz"] = .fake("tide", songs: ["Rare"], provider: "musicbrainz")
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        let store = makeStore()
        store.words = "tide"
        store.searchMusicBrainz()
        try await eventually { !store.isAsking }
        #expect(store.inCatalog.songs.map(\.title) == ["Rare"] && !store.offersMusicBrainz)
        store.searchCatalog()
        try await eventually { !store.isAsking }
        #expect(store.inCatalog.songs.map(\.title) == ["Tide"] && store.offersMusicBrainz)
    }

    @Test func showsOnlySomeArtistsUnderAll() async throws {
        core.answers.catalog["tide"] = .fake("tide", artists: (1...9).map { "Artist \($0)" })
        let store = makeStore()
        search(store, "tide")
        try await eventually { !store.isAsking }
        #expect(store.inCatalog.artists.count == 6)
        store.tab = .artists
        #expect(store.inCatalog.artists.count == 9)
    }

    // MARK: Pages

    @Test func anAlbumPageKnowsHowManySongs() async throws {
        core.answers.remoteAlbums["deezer:Morning"] = FfiRemoteAlbumDetail(
            album: .fake("Morning", tracks: nil), tracks: [.fake("One"), .fake("Two")])
        let page = try await makeStore().album(.fake("Morning", tracks: nil)).get()
        #expect(page.album.trackCount == 2 && page.tracks.count == 2)
    }

    /// The row it was opened from can know more than the page.
    @Test func anAlbumPageKeepsWhatTheRowKnew() async throws {
        var known = FfiOnlineAlbumMatch.fake("Morning")
        known.coverUrl = "https://example.com/a.jpg"
        core.answers.remoteAlbums[known.id] = FfiRemoteAlbumDetail(album: .fake("Morning", tracks: 0), tracks: [.fake("One")])
        let page = try await makeStore().album(known).get()
        #expect(page.album.coverUrl == known.coverUrl && page.album.trackCount == 1)
    }

    @Test func aPageSaysWhyItIsEmpty() async throws {
        let store = makeStore()
        guard case .failure(let miss) = await store.album(.fake("Gone")) else { return #expect(Bool(false)) }
        #expect(miss.end.why == .failed && miss.end.words == "Gone")
        guard case .failure(let other) = await store.artist(id: "deezer:x", name: "Harbor") else { return #expect(Bool(false)) }
        #expect(other.end.words == "Harbor")
    }

    @Test func anArtistWithoutAnIDIsSearchedByName() async throws {
        core.answers.catalog["Harbor"] = .fake("Harbor", artists: ["Harbor"])
        let store = makeStore()
        store.find(artist: " Harbor ")
        #expect(store.words == "Harbor" && store.tab == .artists)
        try await eventually { !store.isAsking }
        #expect(asked == ["catalog Harbor"] && store.inCatalog.artists.count == 1)
    }

    @Test func offlineOnlyAsksNoCatalog() async throws {
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        connection.settings.isOfflineOnly = true
        let store = makeStore()
        search(store, "tide")
        store.searchMusicBrainz()
        try await eventually { store.library != nil }
        try await Task.sleep(for: .milliseconds(300))
        #expect(asked.isEmpty && !store.isAsking && store.notice == nil && store.inCatalog.isEmpty)
        // Searched as soon as it is off.
        connection.settings.isOfflineOnly = false
        store.search()
        try await eventually { store.inCatalog.songs.count == 1 }
    }

    @Test func clearingTheWordsClearsEverything() async throws {
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        let store = makeStore()
        search(store, "tide")
        try await eventually { !store.isAsking }
        search(store, " ")
        #expect(store.library == nil && store.found == nil && store.notice == nil && !store.isAsking)
    }

    @Test func nothingStaysAfterSigningOut() async throws {
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"])
        core.answers.catalogDelays["tide"] = 200
        let store = makeStore()
        search(store, "tide")
        try await eventually { asked.count == 1 }
        store.close()
        try await Task.sleep(for: .milliseconds(300))
        #expect(store.words.isEmpty && store.found == nil && store.library == nil && !store.isAsking && store.notice == nil)
    }
}
