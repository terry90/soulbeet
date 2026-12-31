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
        end: FfiCatalogEnd? = nil, endWhenOwned: FfiCatalogEnd? = .fake(.allOwned), gap: FfiCatalogGap? = nil,
        pending: [FfiCatalogSection] = []
    ) -> FfiRemoteCatalogResults {
        let tab = FfiCatalogTab(end: end, endWhenOwned: endWhenOwned)
        return FfiRemoteCatalogResults(
            query: words, provider: provider, fallbackUsed: false, tracks: songs.map { .fake($0) },
            albums: albums.map { .fake($0) }, artists: artists.map { .fake($0) },
            tabs: FfiCatalogTabs(all: tab, tracks: tab, albums: tab, artists: tab, gap: gap), pending: pending)
    }
}

extension CatalogStore {
    /// All of its rows, in the order of the page.
    var inCatalog: Part.Rows { parts.reduce(into: Part.Rows()) { $0 += $1.rows } }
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

    // MARK: An answer in parts

    @Test func showsEachPartOfAnAnswer() async throws {
        core.answers.catalogParts["tide"] = [
            .fake("tide", songs: ["Tide"], endWhenOwned: nil, pending: [.albums, .artists]),
            .fake("tide", songs: ["Tide", "Tide II"], albums: ["Morning"], endWhenOwned: nil, pending: [.artists]),
        ]
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide", "Tide II"], albums: ["Morning"], artists: ["Harbor"])
        core.answers.catalogDelays["tide"] = 400
        let store = makeStore()
        search(store, "tide")
        try await eventually { store.inCatalog.songs.count == 2 }
        #expect(store.isAsking && store.pending == [.artists] && store.notice == nil && !store.offersMusicBrainz)
        store.tab = .albums
        #expect(store.pending.isEmpty && store.inCatalog.albums.count == 1)
        store.tab = .artists
        #expect(store.pending == [.artists])
        store.tab = .all
        try await eventually { !store.isAsking }
        #expect(store.inCatalog.artists.count == 1 && store.pending.isEmpty && store.offersMusicBrainz && asked.count == 1)
    }

    /// The core calls from a thread of its own, also after other words were asked for.
    @Test func partsOfAnOldQuestionAreDropped() async throws {
        core.answers.catalogDelays = ["old": 400, "new": 200]
        core.answers.catalog["old"] = .fake("old", songs: ["Old"])
        core.answers.catalog["new"] = .fake("new", songs: ["New"])
        let store = makeStore()
        search(store, "old")
        try await eventually { asked.count == 1 }
        let old = try #require(core.answers.catalogListeners["old"])
        search(store, "new")
        await Task.detached { old.onPart(found: .fake("old", songs: ["Old"], pending: [.albums])) }.value
        try await Task.sleep(for: .milliseconds(50))
        #expect(store.inCatalog.isEmpty)
        try await eventually { !store.isAsking }
        old.onPart(found: .fake("old", songs: ["Old"], pending: [.albums]))
        let new = try #require(core.answers.catalogListeners["new"])
        new.onPart(found: .fake("new", pending: [.tracks]))
        try await Task.sleep(for: .milliseconds(50))
        #expect(store.inCatalog.songs.map(\.title) == ["New"] && store.pending.isEmpty)
    }

    @Test func noPartComesAfterSigningOut() async throws {
        core.answers.catalogDelays["tide"] = 200
        let store = makeStore()
        search(store, "tide")
        try await eventually { asked.count == 1 }
        let late = try #require(core.answers.catalogListeners["tide"])
        store.close()
        late.onPart(found: .fake("tide", songs: ["Tide"], pending: [.albums]))
        try await Task.sleep(for: .milliseconds(50))
        #expect(store.found == nil && !store.isAsking && store.pending.isEmpty)
    }

    /// The first part takes the place of what was said before, and of what MusicBrainz is asked to add to.
    @Test func aPartEndsTheWaitOfTheNotice() async throws {
        core.answers.catalogErrors["tide"] = FfiCatalogMiss.Missed(end: .fake(.timedOut))
        let store = makeStore()
        search(store, "tide")
        try await eventually { !store.isAsking }
        core.answers.catalogErrors = [:]
        core.answers.catalogParts["tide"] = [
            .fake("tide", albums: ["Morning"], end: .fake(.otherTab), endWhenOwned: nil, pending: [.artists])
        ]
        core.answers.catalog["tide"] = .fake("tide", albums: ["Morning"], artists: ["Harbor"])
        core.answers.catalogDelays["tide"] = 200
        store.tab = .tracks
        store.tryAgain()
        #expect(store.notice?.isAsking == true)
        try await eventually { store.notice?.end.why == .otherTab }
        // Of the songs, everything is known.
        #expect(store.isAsking && store.notice?.isAsking == false && store.pending.isEmpty)
        try await eventually { !store.isAsking }
    }

    // MARK: The order of the page

    private typealias Found = FfiRemoteCatalogResults

    /// The catalog from top to bottom, as it is read out under All.
    private func page(_ store: CatalogStore) -> [String] {
        store.parts.flatMap { part in
            [headingText(part.kind)] + part.rows.artists.map(\.name) + part.rows.songs.map(\.title) + part.rows.albums.map(\.title)
                + (part.isPending ? [pendingText(part.kind)] : [])
        }
    }

    /// Hands over the parts of an answer one by one, and gives the page after each of them.
    private func pages(_ store: CatalogStore, _ parts: Found...) async throws -> [[String]] {
        core.answers.catalogDelays["tide"] = 5_000
        search(store, "tide")
        try await eventually { core.answers.catalogListeners["tide"] != nil }
        let listener = try #require(core.answers.catalogListeners["tide"])
        var pages: [[String]] = []
        for part in parts {
            listener.onPart(found: part)
            try await eventually { store.found == part }
            pages.append(page(store))
        }
        return pages
    }

    @Test(arguments: [
        [FfiCatalogSection.tracks, .albums, .artists], [.tracks, .artists, .albums], [.albums, .tracks, .artists],
        [.albums, .artists, .tracks], [.artists, .tracks, .albums], [.artists, .albums, .tracks],
    ])
    func whatComesLaterStandsBelowWhatIsShown(kinds: [FfiCatalogSection]) async throws {
        func found(_ there: ArraySlice<FfiCatalogSection>) -> Found {
            .fake(
                "tide", songs: there.contains(.tracks) ? ["Tide"] : [], albums: there.contains(.albums) ? ["Morning"] : [],
                artists: there.contains(.artists) ? ["Harbor"] : [], endWhenOwned: nil,
                pending: [.tracks, .albums, .artists].filter { !there.contains($0) })
        }
        let row = [FfiCatalogSection.tracks: "Tide", .albums: "Morning", .artists: "Harbor"]
        let shown = try await pages(makeStore(), found([]), found(kinds.prefix(1)), found(kinds.prefix(2)), found(kinds[...]))
        for (count, page) in shown.enumerated() {
            let rows = kinds.prefix(count).flatMap { [headingText($0), row[$0]!] }
            let places = found(kinds.prefix(count)).pending.flatMap { [headingText($0), pendingText($0)] }
            #expect(page == rows + places)
        }
    }

    @Test func anAnswerThatIsThereAtOnceHasArtistsThenTracksThenAlbums() async throws {
        let whole = Found.fake("tide", songs: ["Tide"], albums: ["Morning"], artists: ["Harbor"])
        #expect(try await pages(makeStore(), whole) == [["Artists", "Harbor", "Tracks", "Tide", "Albums", "Morning"]])
    }

    @Test func moreOfAKindFurtherUpStandsBelowWithItsHeading() async throws {
        let shown = try await pages(
            makeStore(),
            .fake("tide", songs: ["Tide"], albums: ["Morning"], endWhenOwned: nil, pending: [.tracks, .artists]),
            .fake("tide", songs: ["Tide", "Tide II"], albums: ["Morning"], endWhenOwned: nil, pending: [.artists]),
            .fake("tide", songs: ["Tide", "Tide II"], albums: ["Morning"], artists: ["Harbor"]))
        let first = ["Tracks", "Tide", "Albums", "Morning"]
        #expect(shown[0] == first + ["Tracks", "Looking for tracks", "Artists", "Looking for artists"])
        #expect(shown[1] == first + ["Tracks", "Tide II", "Artists", "Looking for artists"])
        #expect(shown[2] == first + ["Tracks", "Tide II", "Artists", "Harbor"])
    }

    @Test func moreOfTheLastKindGoesOnUnderItsHeading() async throws {
        let shown = try await pages(
            makeStore(), .fake("tide", songs: ["Tide"], endWhenOwned: nil, pending: [.tracks, .artists]),
            .fake("tide", songs: ["Tide", "Tide II"], artists: ["Harbor"]))
        #expect(shown[0] == ["Tracks", "Tide", "Looking for tracks", "Artists", "Looking for artists"])
        #expect(shown[1] == ["Tracks", "Tide", "Tide II", "Artists", "Harbor"])
    }

    /// The song stands above, as part of the library.
    @Test func whatTheLibraryHasLeavesNoSecondHeading() async throws {
        var mine = FfiTrack.fake("1")
        mine.title = "Tide"
        core.answers.songs = [mine]
        core.answers.listsSongs = true
        let store = makeStore()
        await store.refreshOwned()
        let shown = try await pages(
            store, .fake("tide", albums: ["Morning"], endWhenOwned: nil, pending: [.tracks, .albums]),
            .fake("tide", songs: ["Tide"], albums: ["Morning"], endWhenOwned: nil, pending: [.albums]),
            .fake("tide", songs: ["Tide"], albums: ["Morning", "Night"]))
        #expect(store.inLibrary.songs.map(\.id) == ["1"])
        #expect(shown[0] == ["Albums", "Morning", "Tracks", "Looking for tracks", "Albums", "Looking for albums"])
        #expect(shown[1] == ["Albums", "Morning", "Looking for albums"] && shown[2] == ["Albums", "Morning", "Night"])
    }

    @Test func allPartsTogetherShowOnlySomeArtists() async throws {
        let artists = (1...9).map { "Artist \($0)" }
        let store = makeStore()
        let shown = try await pages(
            store, .fake("tide", albums: ["Morning"], artists: Array(artists.prefix(4)), endWhenOwned: nil, pending: [.artists]),
            .fake("tide", albums: ["Morning"], artists: artists))
        #expect(shown[1] == ["Artists"] + artists[..<4] + ["Albums", "Morning", "Artists"] + artists[4..<6])
        store.tab = .artists
        #expect(store.parts.count == 1 && store.inCatalog.artists.map(\.name) == artists)
    }

    @Test func aKindThatCameTwiceIsOnePartOfItsTab() async throws {
        let store = makeStore()
        _ = try await pages(
            store, .fake("tide", songs: ["Tide"], albums: ["Morning"], endWhenOwned: nil, pending: [.tracks]),
            .fake("tide", songs: ["Tide", "Tide II"], albums: ["Morning"], endWhenOwned: nil, pending: [.tracks]))
        store.tab = .tracks
        #expect(page(store) == ["Tracks", "Tide", "Tide II", "Looking for tracks"])
        store.tab = .albums
        #expect(page(store) == ["Albums", "Morning"])
    }

    /// Search asks for the same words again whenever its page comes back.
    @Test func thePageIsTheSameOnTheWayBack() async throws {
        let store = makeStore()
        let (first, whole) = (
            Found.fake("tide", albums: ["Morning"], endWhenOwned: nil, pending: [.tracks, .artists]),
            Found.fake("tide", songs: ["Tide"], albums: ["Morning"], artists: ["Harbor"])
        )
        _ = try await pages(store, first)
        // What comes while another tab is shown stands below, too.
        store.tab = .tracks
        core.answers.catalogListeners["tide"]?.onPart(found: whole)
        try await eventually { store.found == whole }
        store.tab = .all
        let (shown, names) = (page(store), store.parts.map(\.id))
        #expect(shown == ["Albums", "Morning", "Artists", "Harbor", "Tracks", "Tide"])
        store.search()
        try await eventually { core.journal.all.filter { $0 == "search tide" }.count == 2 }
        #expect(page(store) == shown && store.parts.map(\.id) == names && asked.count == 1)
    }

    @Test func aFilledPlaceStaysTheSamePart() async throws {
        let store = makeStore()
        _ = try await pages(store, .fake("tide", songs: ["Tide"], albums: ["Morning"], endWhenOwned: nil, pending: [.tracks, .artists]))
        let before = store.parts.map(\.id)
        let whole = Found.fake("tide", songs: ["Tide", "Tide II"], albums: ["Morning"], artists: ["Harbor"])
        core.answers.catalogListeners["tide"]?.onPart(found: whole)
        try await eventually { store.found == whole }
        #expect(Set(before).count == 4 && Set(store.parts.map(\.id)) == Set(before))
    }

    /// Asked again, the catalog can find less.
    @Test func rowsThatAreGoneLeaveNoPlace() {
        let shown = [
            CatalogBlock(kind: .tracks, places: 0..<2), CatalogBlock(kind: .albums, places: 0..<3),
            CatalogBlock(kind: .tracks, places: 2..<5),
        ]
        let now: [FfiCatalogSection: Int] = [.tracks: 1, .artists: 2]
        #expect(
            arranged(below: shown) { now[$0] ?? 0 }
                == [CatalogBlock(kind: .tracks, places: 0..<1), CatalogBlock(kind: .artists, places: 0..<2)])
    }

    @Test func aNewQuestionStartsAnew() async throws {
        let whole = Found.fake("tide", songs: ["Tide"], albums: ["Morning"], artists: ["Harbor"])
        core.answers.catalogParts["tide"] = [.fake("tide", albums: ["Morning"], endWhenOwned: nil, pending: [.tracks, .artists])]
        core.answers.catalogParts["tides"] = [.fake("tides", songs: ["Tide"], endWhenOwned: nil, pending: [.albums, .artists])]
        core.answers.catalogDelays = ["tide": 200, "tides": 200, "tide musicbrainz": 200]
        core.answers.catalog = ["tide": whole, "tides": whole, "tide musicbrainz": whole]
        let store = makeStore()
        search(store, "tide")
        try await eventually { !store.isAsking }
        let late = ["Albums", "Morning", "Artists", "Harbor", "Tracks", "Tide"]
        #expect(page(store) == late)
        store.searchMusicBrainz()
        #expect(page(store) == late)
        try await eventually { !store.isAsking }
        #expect(page(store) == ["Artists", "Harbor", "Tracks", "Tide", "Albums", "Morning"])
        search(store, "tides")
        try await eventually { !store.isAsking }
        #expect(page(store) == ["Tracks", "Tide", "Artists", "Harbor", "Albums", "Morning"])
    }

    @Test func whatIsMissingIsToldAtTheEndAndComesBelow() async throws {
        core.answers.catalogParts["tide"] = [
            .fake("tide", albums: ["Morning"], endWhenOwned: nil, gap: .tracks, pending: [.artists])
        ]
        core.answers.catalog["tide"] = .fake("tide", albums: ["Morning"], artists: ["Harbor"], gap: .tracks)
        core.answers.catalogDelays["tide"] = 200
        let store = makeStore()
        search(store, "tide")
        try await eventually { store.found != nil }
        #expect(store.isAsking && store.gap == nil)
        try await eventually { !store.isAsking }
        #expect(store.gap == .tracks)
        core.answers.catalogParts = [:]
        core.answers.catalog["tide"] = .fake("tide", songs: ["Tide"], albums: ["Morning"], artists: ["Harbor"])
        store.tryAgain()
        #expect(store.gap == .tracks)
        try await eventually { !store.isAsking }
        #expect(page(store) == ["Albums", "Morning", "Artists", "Harbor", "Tracks", "Tide"] && store.gap == nil)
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

    private func artist(_ albums: String..., pending: Bool = false) -> FfiRemoteArtistDetail {
        FfiRemoteArtistDetail(
            artist: .fake("Harbor"), provider: "musicbrainz", others: [], topTracks: [], albums: albums.map { .fake($0) },
            albumsPending: pending)
    }

    @Test func theAlbumsOfAnArtistAreThereBeforeTheRest() async throws {
        core.answers.artistParts["a"] = artist("Morning", pending: true)
        core.answers.remoteArtists["a"] = artist("Tide", "Morning")
        core.answers.holdsArtists = true
        let store = makeStore()
        var shown: [[String]] = []
        let page = Task { await store.artist(id: "a", name: "Harbor") { shown.append($0.albums.map(\.title)) } }
        try await eventually { !shown.isEmpty }
        #expect(shown == [["Morning"]])
        core.answers.holdsArtists = false
        #expect(try await page.value.get().albums.map(\.title) == ["Tide", "Morning"])
        #expect(shown.count == 1)
    }

    @Test func lateAlbumsMoveNothingThatWasSeen() {
        let (first, whole) = (artist("Morning", pending: true), artist("Tide", "Morning", "Night"))
        func titles(_ page: ArtistPage) -> [String] { page.detail.albums.map(\.title) }
        #expect(titles(.after(ArtistPage(first), whole)) == ["Tide", "Morning", "Night"])

        var page = ArtistPage.after(nil, first)
        page.hasSeenAlbums = true
        page = .after(page, whole)
        #expect(titles(page) == ["Morning"] && page.late.map(\.title) == ["Tide", "Night"])
        #expect(!page.detail.albumsPending)
        page.showLate()
        #expect(titles(page) == ["Tide", "Night", "Morning"] && page.late.isEmpty)
    }

    @Test func anAlbumThatAnotherCatalogShowsByAnotherEditionIsNotOfferedAgain() {
        func stage(_ id: String) -> FfiRemoteArtistDetail {
            var stage = artist("Morning")
            stage.albums[0].id = id
            stage.albums[0].releaseGroupMbid = "group"
            return stage
        }
        var page = ArtistPage(stage("cd"))
        page.hasSeenAlbums = true
        #expect(ArtistPage.after(page, stage("vinyl")).late.isEmpty)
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
