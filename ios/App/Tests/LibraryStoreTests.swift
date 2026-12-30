import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
struct LibraryStoreTests {
    private let core = FakeCore()
    private var library: LibraryStore { LibraryStore { [core] in core } }

    @Test func keepsTheOrderOfTheIDsAndLeavesOutUnknownOnes() async throws {
        core.answers.songs = [.fake("a"), .fake("b"), .fake("c")]
        let songs = try await library.songs(ids: ["c", "gone", "a", "c"])
        #expect(songs.map(\.id) == ["c", "a", "c"])
    }

    @Test func searchesOnlyThePhone() async throws {
        _ = try await library.search("  blue ")
        #expect(core.journal.all == ["search blue"])
    }

    @Test(arguments: ["", "   "])
    func blankSearchAsksNothing(text: String) async throws {
        let found = try await library.search(text)
        #expect(found.localTracks.isEmpty && core.journal.all.isEmpty)
    }

    @Test func readsEveryPageOfSongs() async throws {
        core.answers.listsSongs = true
        core.answers.songs = (0..<1001).map { .fake("s\($0)") }
        #expect(try await library.songs(by: ListOrder(key: .title)).count == 1001)
        #expect(core.journal.all == ["songs title up 0+500", "songs title up 500+500", "songs title up 1000+500"])
    }

    @Test(arguments: [
        (SortKey.title, "title up", "title down"), (.artist, "artist up", "artist down"), (.album, "album up", "album down"),
        (.recentlyAdded, "recentlyAdded down", "recentlyAdded up"), (.plays, "playCount down", "playCount up"),
        (.rating, "rating down", "rating up"), (.year, "year down", "year up"), (.duration, "duration down", "duration up"),
    ])
    func asksTheCoreForTheChosenOrder(key: SortKey, forwards: String, reversed: String) async throws {
        _ = try await library.songs(by: ListOrder(key: key))
        _ = try await library.songs(by: ListOrder(key: key, isReversed: true))
        #expect(core.journal.all == ["songs \(forwards) 0+500", "songs \(reversed) 0+500"])
    }

    @Test func songsWithoutStarsComeLast() async throws {
        core.answers.listsSongs = true
        core.answers.songs = ["a", "b", "c"].map { .fake($0) }
        (core.answers.songs[1].userRating, core.answers.songs[2].userRating) = (2, 5)
        #expect(try await library.songs(by: ListOrder(key: .rating, isReversed: true)).map(\.id) == ["b", "c", "a"])
    }

    @Test func sortsAlbums() async throws {
        core.answers.albums = [("a", "Zoo", "2026-01-02"), ("b", "Ant", "2026-03-01"), ("c", "Moon", "2025-01-01")].map {
            var album = FfiAlbum.fake($0.0)
            (album.name, album.createdAt) = ($0.1, $0.2)
            return album
        }
        func ids(_ key: SortKey, _ reversed: Bool = false) async throws -> String {
            try await library.albums(by: ListOrder(key: key, isReversed: reversed)).map(\.id).joined()
        }
        #expect(try await ids(.title) == "bca")
        #expect(try await ids(.recentlyAdded) == "bac")
        #expect(try await ids(.recentlyAdded, true) == "cab")
    }

    @Test func withoutALibraryThereIsNothing() async throws {
        let library = LibraryStore { nil }
        let songs = try await library.songs(ids: ["a"])
        let albums = try await library.albums()
        #expect(songs.isEmpty && albums.isEmpty)
    }

    @Test func leavesOutHiddenSongs() async throws {
        core.answers.songs = [.fake("a", album: "x"), .fake("b", album: "x")]
        core.answers.pins = [.track(id: "a"), .track(id: "b")]
        let library = library
        let before = library.version
        library.hidden = ["a"]
        #expect(library.version > before)
        #expect(try await library.songs(ofPlaylist: "p").map(\.id) == ["b"])
        #expect(try await library.downloaded().songs.map(\.id) == ["b"])
        // The queue needs it until it is really gone.
        #expect(try await library.songs(ids: ["a", "b"]).count == 2)
    }

    @Test func sortsWhatIsKeptIntoGroups() async throws {
        core.answers.songs = [.fake("a"), .fake("b")]
        core.answers.albums = [
            FfiAlbum(
                id: "x", name: "X", artistId: nil, artistName: "Artist", year: nil, genre: nil, songCount: 1,
                durationSecs: 200, coverArtId: nil, starred: false, createdAt: nil, updatedAt: 0)
        ]
        core.answers.playlists = [
            FfiPlaylist(
                id: "p", name: "P", comment: nil, owner: nil, songCount: 1, durationSecs: 200, coverArtId: nil, isSmart: false,
                kind: "", slug: nil, changedAt: nil, offlinePriority: false, updatedAt: 0)
        ]
        core.answers.pins = [
            .track(id: "b"), .album(id: "x"), .album(id: "gone"), .playlist(id: "p"), .playlist(id: "gone"),
            .track(id: "gone"), .track(id: "a"),
        ]
        let kept = try await library.downloaded()
        #expect(kept.albums.map(\.id) == ["x"] && kept.playlists.map(\.id) == ["p"] && kept.songs.map(\.id) == ["b", "a"])
    }

    @Test(arguments: [(0, "0 MB"), (1_200_000_000, "1.2 GB"), (4_000_000_000, "4 GB"), (50_000_000, "50 MB")] as [(UInt64, String)])
    func sizesAreShort(bytes: UInt64, text: String) { #expect(sizeText(bytes) == text) }

    /// Navidrome has pages only for the artists of albums. A guest's name leads to the album's artist.
    @Test func aGuestLeadsToTheArtistOfTheAlbum() async throws {
        core.answers.artists = [
            FfiArtist(
                id: "logic", name: "Logic", albumCount: 1, coverArtId: nil, starred: false, musicbrainzId: nil,
                updatedAt: 0)
        ]
        core.answers.albums = [
            FfiAlbum(
                id: "everybody", name: "Everybody", artistId: "logic", artistName: "Logic", year: nil, genre: nil,
                songCount: 1, durationSecs: 200, coverArtId: nil, starred: false, createdAt: nil, updatedAt: 0)
        ]
        let own = try await library.artist(id: "logic", albumID: "everybody")
        let guest = try await library.artist(id: "logic and guests", albumID: "everybody")
        let unknown = try await library.artist(id: "guest", albumID: nil)
        #expect(own?.artist.id == "logic" && own?.albums.count == 1)
        #expect(guest?.artist.id == "logic" && guest?.albums.count == 1)
        #expect(unknown == nil)
    }

    // MARK: Home

    private func tile(
        _ song: String, at index: UInt32 = 2, finishing: Bool = false, playlist: Bool = false, of collection: String = "x"
    ) -> FfiResumeTile {
        FfiResumeTile(
            playlist: playlist, collectionId: collection, title: "X", subtitle: "", coverArtId: nil, slug: nil, kind: nil,
            songId: song, index: index, positionMs: 42_500, durationMs: 120_000, finishing: finishing)
    }

    @Test func homeShowsTheNewestAlbums() async throws {
        core.answers.albums =
            [.fake("undated")] + (10...24).map { .fake("\($0)", created: "2026-12-\($0)T00:00:00Z") }
        core.answers.tiles = (0..<8).map { tile("\($0)") }
        let home = try await library.home()
        #expect(home.albums.map(\.id) == (13...24).reversed().map(String.init))
        #expect(home.tiles.map(\.songId) == (0..<6).map(String.init))
        core.answers.albums = [.fake("undated"), .fake("old", created: "2020-01-01T00:00:00Z")]
        #expect(try await library.home().albums.map(\.id) == ["old", "undated"])
    }

    @Test func homeShowsEveryPlaylistOnce() async throws {
        core.answers.playlists = [.mix("drive"), .own("Road Trip"), .mix("taste_island_core_1")]
        let home = try await library.home()
        #expect(home.mixes.topMoments.count == 1 && home.mixes.dailyMixes.count == 1)
        #expect(home.playlists.map(\.name) == ["Road Trip"])
        #expect(!home.isEmpty)
        // A library with nothing but mixes is not empty.
        core.answers.playlists = [.mix("drive")]
        #expect(try await library.home().isEmpty == false)
    }

    @Test func mixesGetTheCoverOfTheirFirstSong() async throws {
        var songs = [FfiTrack.fake("a"), .fake("b")]
        songs[0].coverArtId = nil
        songs[1].coverArtId = "cover-b"
        core.answers.songs = songs
        core.answers.playlists = [.mix("drive"), .own("Road Trip", cover: "own"), .own("Empty", songs: 0)]
        #expect(try await library.playlists().map(\.coverArtId) == ["cover-b", "own", nil])
    }

    /// The same cases as in Soulbeet's own test.
    @Test func resumesAtTheSongAndNeverAtTheWrongPlace() {
        func place(_ tile: FfiResumeTile, _ ids: [String]) -> [Double] {
            let start = start(of: tile, in: ids)
            return [Double(start.index), start.seconds]
        }
        #expect(place(tile("song"), ["song", "b", "song"]) == [2, 42.5])
        #expect(place(tile("song"), ["b", "song"]) == [1, 42.5])
        #expect(place(tile("song"), ["a", "b", "c"]) == [0, 0])
        #expect(place(tile("song", finishing: true), ["a", "song", "c"]) == [2, 0])
        #expect(place(tile("song", finishing: true), ["a", "song"]) == [0, 0])
        #expect(place(tile("song"), []) == [0, 0])
    }

    private func playlist(_ playlist: FfiPlaylist, _ ids: [String]) {
        core.answers.songs = Set(ids).sorted().map { .fake($0) }
        core.answers.playlists = [playlist]
        core.answers.members[.playlist(id: playlist.id)] = ids
    }

    @Test func aPlaylistStartsWithTheNewest() async throws {
        playlist(.own("p"), ["b", "a", "b", "c"])
        #expect(try await library.songs(ofPlaylist: "p").map(\.id) == ["c", "b", "a", "b"])
        #expect(try await library.playlist(id: "p").songs.map(\.id) == ["c", "b", "a", "b"])
        // Downloads, the player and the places on the server need the server's order.
        #expect(try await library.songs(in: .playlist(id: "p")).map(\.id) == ["b", "a", "b", "c"])
    }

    @Test func mixesKeepTheirOrder() async throws {
        playlist(.mix("drive"), ["b", "a", "c"])
        #expect(try await library.songs(ofPlaylist: "drive").map(\.id) == ["b", "a", "c"])
        var smart = FfiPlaylist.own("smart")
        smart.isSmart = true
        playlist(smart, ["b", "a", "c"])
        #expect(try await library.playlist(id: "smart").songs.map(\.id) == ["b", "a", "c"])
    }

    @Test func aPlaylistFollowsItsOwnChoice() async throws {
        let account = Account(server: URL(filePath: "/"), userID: "u1", username: "alice")
        let choices = ListChoices { account }
        let library = LibraryStore(choices: choices) { [core] in core }
        playlist(.own("p"), ["b", "c", "a"])
        choices.choose(.title, for: .playlist(id: "p", isMix: false))
        #expect(try await library.songs(ofPlaylist: "p").map(\.id) == ["a", "b", "c"])
        // Goes on with the next one of that order.
        let songs = try await library.songs(of: tile("b", finishing: true, playlist: true, of: "p"))
        #expect(songs.map(\.id) == ["a", "b", "c"])
        #expect(start(of: tile("b", finishing: true, playlist: true, of: "p"), in: songs.map(\.id)).index == 2)
        choices.choose(.custom, for: .playlist(id: "p", isMix: false))
        #expect(try await library.songs(ofPlaylist: "p").map(\.id) == ["b", "c", "a"])
    }

    @Test func aTileOpensItsSongs() async throws {
        core.answers.songs = [.fake("a", album: "x"), .fake("b", album: "y")]
        core.answers.members[.playlist(id: "x")] = ["b"]
        #expect(try await library.songs(of: tile("a")).map(\.id) == ["a"])
        #expect(try await library.songs(of: tile("b", playlist: true)).map(\.id) == ["b"])
    }
}
