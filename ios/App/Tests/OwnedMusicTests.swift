import SoulbeetCore
import Testing

@testable import Soulbeet

extension FfiOnlineTrackMatch {
    /// With the keys of the core, as a search gives them.
    static func fake(_ title: String, artist: String = "Artist", id: String? = nil, album: String = "Album") -> FfiOnlineTrackMatch {
        FfiOnlineTrackMatch(
            id: id ?? "deezer:\(title)", mbid: "", releaseMbid: nil, title: title, artist: artist, artistId: "deezer:a1",
            album: album, albumId: "deezer:b1", durationSecs: 200, year: 2021, coverUrl: nil, variantLabel: nil,
            provider: "deezer", nameKey: FfiOnlineAlbumMatch.fake(title, artist: artist).nameKey)
    }
}

extension FfiOnlineAlbumMatch {
    static func fake(_ title: String, artist: String = "Artist", tracks: UInt32? = 10, id: String? = nil) -> FfiOnlineAlbumMatch {
        keyedAlbum(
            album: FfiOnlineAlbumMatch(
                id: id ?? "deezer:\(title)", title: title, artist: artist, artistId: "deezer:a1", releaseDate: "2021-05-21",
                coverUrl: nil, mbid: nil, releaseTypes: ["Album"], trackCount: tracks, provider: "deezer", nameKey: nil,
                libraryKey: nil))
    }
}

extension FfiOnlineArtistMatch {
    static func fake(_ name: String, fans: UInt64? = 438_300) -> FfiOnlineArtistMatch {
        FfiOnlineArtistMatch(
            id: "deezer:\(name)", name: name, disambiguation: nil, pictureUrl: nil, fanCount: fans, mbid: nil, provider: "deezer")
    }
}

struct OwnedMusicTests {
    private func song(_ title: String, by artist: String, id: String = "s") -> FfiTrack {
        var song = FfiTrack.fake(id)
        song.title = title
        song.artistName = artist
        return song
    }

    private func album(_ title: String, by artist: String, songs: Int64, id: String = "a") -> FfiAlbum {
        var album = FfiAlbum.fake(id)
        album.name = title
        album.artistName = artist
        album.songCount = songs
        album.libraryKey = FfiOnlineAlbumMatch.fake(title, artist: artist).libraryKey
        return album
    }

    @Test func matchesNamesWithoutCaseAccentsAndPunctuation() {
        let owned = OwnedMusic(songs: [song("Don't Fear the Reaper", by: "Blue Oyster Cult")], albums: [])
        #expect(owned.song(.fake("(Don’t Fear) The Reaper", artist: "Blue Öyster Cult"))?.id == "s")
        #expect(owned.song(.fake("Don't Fear the Reaper", artist: "Someone Else")) == nil)
    }

    @Test func aLiveVersionIsAnotherSong() {
        let owned = OwnedMusic(songs: [song("Zombie", by: "The Cranberries")], albums: [])
        #expect(owned.song(.fake("Zombie (Live)", artist: "The Cranberries")) == nil)
    }

    @Test func aSongWithoutANameIsNotTheSameAsAnother() {
        let owned = OwnedMusic(songs: [song("", by: "")], albums: [])
        #expect(owned.song(.fake("", artist: "")) == nil)
    }

    @Test func anAlbumWithMissingSongsIsNotWhole() {
        let owned = OwnedMusic(songs: [], albums: [album("Tide", by: "Artist", songs: 9)])
        #expect(owned.album(.fake("Tide"))?.id == "a")
        #expect(!owned.hasWhole(.fake("Tide", tracks: 10)) && owned.hasWhole(.fake("Tide", tracks: 9)))
        // A catalog that does not say how many cannot tell the two apart.
        #expect(owned.hasWhole(.fake("Tide", tracks: nil)) && !owned.hasWhole(.fake("Other")))
    }

    @Test func theFullestEditionCounts() {
        let owned = OwnedMusic(
            songs: [], albums: [album("Tide", by: "Artist", songs: 3, id: "a"), album("Tide", by: "Artist", songs: 12, id: "b")])
        #expect(owned.album(.fake("Tide"))?.id == "b")
    }
}
