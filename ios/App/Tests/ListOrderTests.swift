import SoulbeetCore
import Testing

@testable import Soulbeet

struct ListOrderTests {
    private func song(
        _ id: String, _ title: String = "T", artist: String = "A", album: String = "B", disc: Int64? = nil, track: Int64? = nil,
        year: Int64? = nil
    ) -> FfiTrack {
        var song = FfiTrack.fake(id, album: album)
        song.title = title
        song.artistName = artist
        song.albumName = album
        song.discNumber = disc
        song.trackNumber = track
        song.year = year
        return song
    }

    private func ids(_ songs: [FfiTrack], _ key: SortKey, reversed: Bool = false, given: GivenOrder = .newestFirst) -> String {
        sorted(songs, by: ListOrder(key: key, isReversed: reversed), given: given).map(\.id).joined()
    }

    @Test func optionsAndDefaults() {
        let own = SortedList.playlist(id: "p", isMix: false), mix = SortedList.playlist(id: "p", isMix: true)
        #expect(own.options.map(\.title) == ["Recently Added", "Title", "Artist", "Album", "Custom Order"])
        #expect(mix.options == own.options)
        #expect(own.standard == ListOrder(key: .recentlyAdded) && mix.standard == ListOrder(key: .custom))
        #expect(SortedList.downloaded.options.map(\.title) == ["Recently Downloaded", "Title", "Artist", "Album", "Year"])
        #expect(
            SortedList.songs.options.map(\.title)
                == ["Title", "Artist", "Album", "Recently Added", "Most Played", "Rating", "Year", "Duration"])
        #expect(SortedList.albums.options.map(\.title) == ["Title", "Artist", "Recently Added", "Year"])
        #expect(SortedList.favorites.options.map(\.title) == ["Recently Added", "Title", "Artist", "Album"])
        for list in [SortedList.downloaded, .songs, .favorites, .albums] { #expect(list.standard == ListOrder(key: list.options[0])) }
    }

    @Test func sortsSongs() {
        let songs = [
            song("a", "Echo 10", artist: "beta", album: "Zoo", year: 1999), song("b", "echo", artist: "Gamma", album: "ant", year: 2020),
            song("c", "Echo 2", artist: "Alpha", album: "Moon", year: 2005),
        ]
        #expect(ids(songs, .title) == "bca" && ids(songs, .title, reversed: true) == "acb")
        #expect(ids(songs, .artist) == "cab" && ids(songs, .artist, reversed: true) == "bac")
        #expect(ids(songs, .album) == "bca" && ids(songs, .album, reversed: true) == "acb")
        #expect(ids(songs, .year) == "bca" && ids(songs, .year, reversed: true) == "acb")
    }

    /// Up means that it starts with A or with the lowest.
    @Test func theArrowTellsTheDirection() {
        for key in [SortKey.title, .artist, .album, .custom] {
            #expect(ListOrder(key: key).isAscending && !ListOrder(key: key, isReversed: true).isAscending, "\(key)")
        }
        for key in [SortKey.recentlyAdded, .recentlyDownloaded, .plays, .rating, .year, .duration] {
            #expect(!ListOrder(key: key).isAscending && ListOrder(key: key, isReversed: true).isAscending, "\(key)")
        }
    }

    @Test func sortsByWhatWasHeardAndRated() {
        var songs = [song("a"), song("b"), song("c")]
        (songs[0].playCount, songs[1].playCount, songs[2].playCount) = (3, 0, 12)
        (songs[0].userRating, songs[1].userRating, songs[2].userRating) = (0, 2, 5)
        (songs[0].durationSecs, songs[1].durationSecs, songs[2].durationSecs) = (200, 90, 400)
        #expect(ids(songs, .plays) == "cab" && ids(songs, .plays, reversed: true) == "bac")
        // Those without stars come last in both directions.
        #expect(ids(songs, .rating) == "cba" && ids(songs, .rating, reversed: true) == "bca")
        #expect(ids(songs, .duration) == "cab" && ids(songs, .duration, reversed: true) == "bac")
    }

    @Test func equalSongsKeepAlbumOrder() {
        let songs = [
            song("d", artist: "A", disc: 2, track: 1), song("c", artist: "A", disc: 1, track: 10),
            song("b", artist: "A", disc: 1, track: 2), song("z", artist: "Z", album: "C"),
        ]
        #expect(ids(songs, .artist) == "bcdz" && ids(songs, .artist, reversed: true) == "zbcd")
    }

    /// Many artists on one album, and two albums with the same name.
    @Test func albumsStayTogether() {
        var other = song("x", artist: "A", album: "Hits", track: 1)
        other.albumId = "Other"
        let songs = [
            song("b", artist: "A", album: "Hits", track: 2), other, song("a", artist: "Z", album: "Hits", track: 1),
        ]
        #expect(ids(songs, .album) == "abx")
    }

    @Test func songsWithoutAYearComeLast() {
        let songs = [song("n"), song("o", year: 1980), song("z", year: 0), song("p", year: 2020)]
        #expect(ids(songs, .year) == "ponz" && ids(songs, .year, reversed: true) == "opnz")
    }

    @Test func recentlyAddedTurnsAPlaylistAround() {
        let songs = [song("a"), song("b"), song("a"), song("c")]
        #expect(ids(songs, .recentlyAdded, given: .oldestFirst) == "caba")
        #expect(ids(songs, .recentlyAdded, reversed: true, given: .oldestFirst) == "abac")
        #expect(ids(songs, .custom, given: .oldestFirst) == "abac" && ids(songs, .custom, reversed: true, given: .oldestFirst) == "caba")
    }

    @Test(arguments: [SortKey.recentlyAdded, .recentlyDownloaded])
    func newestStaysFirst(key: SortKey) {
        let songs = [song("c"), song("a"), song("b")]
        #expect(ids(songs, key) == "cab" && ids(songs, key, reversed: true) == "bac")
    }

    @Test func sortsAlbumsAndPlaylists() {
        func album(_ id: String, _ name: String, _ artist: String, _ year: Int64?) -> FfiAlbum {
            var album = FfiAlbum.fake(id)
            (album.name, album.artistName, album.year) = (name, artist, year)
            return album
        }
        let albums = [album("a", "zoo", "Beta", 2001), album("b", "Ant", "gamma", nil), album("c", "Moon", "Alpha", 2010)]
        func albumIDs(_ key: SortKey, _ reversed: Bool = false) -> String {
            sorted(albums, by: ListOrder(key: key, isReversed: reversed)).map(\.id).joined()
        }
        #expect(albumIDs(.recentlyDownloaded) == "abc" && albumIDs(.recentlyDownloaded, true) == "cba")
        #expect(albumIDs(.title) == "bca" && albumIDs(.album) == "bca" && albumIDs(.artist) == "cab")
        #expect(albumIDs(.year) == "cab" && albumIDs(.year, true) == "acb")

        let playlists = ["road", "Dinner", "Morning"].map { FfiPlaylist.own($0) }
        for key in [SortKey.title, .artist, .album, .year] {
            #expect(sorted(playlists, by: ListOrder(key: key)).map(\.name) == ["Dinner", "Morning", "road"], "\(key)")
        }
        #expect(sorted(playlists, by: ListOrder(key: .title, isReversed: true)).map(\.name) == ["road", "Morning", "Dinner"])
        #expect(sorted(playlists, by: ListOrder(key: .recentlyDownloaded)) == playlists)
    }

    @Test func pinnedPlaylistsStandOnTop() {
        let playlists = ["a", "b", "c", "d"].map { FfiPlaylist.own($0) }
        #expect(pinnedFirst(playlists, pins: ["d", "b"]).map(\.id) == ["d", "b", "a", "c"])
        #expect(pinnedFirst(playlists, pins: []) == playlists)
        // Deleted on the server, or not here yet.
        #expect(pinnedFirst(playlists, pins: ["gone", "c"]).map(\.id) == ["c", "a", "b", "d"])
        #expect(pinnedFirst([], pins: ["a"]).isEmpty)
    }

    @Test func movesPinnedPlaylists() {
        let pins = ["a", "b", "c"]
        #expect(moved(pins, from: [2], to: 0) == ["c", "a", "b"])
        #expect(moved(pins, from: [0], to: 2) == ["b", "a", "c"])
        #expect(moved(pins, from: [1], to: 1) == pins)
        // Dropped among the playlists that are not pinned: the last of the pinned ones.
        #expect(moved(pins, from: [0], to: 7) == ["b", "c", "a"])
        #expect(moved(pins, from: [5], to: 0) == pins)
    }

    @Test func knowsMixes() {
        var smart = FfiPlaylist.own("smart")
        smart.isSmart = true
        #expect(FfiPlaylist.mix("daily_1").isMix && smart.isMix && !FfiPlaylist.own("mine").isMix)
        var blank = FfiPlaylist.own("blank")
        blank.slug = ""
        #expect(!blank.isMix)
    }
}
