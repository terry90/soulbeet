import SoulbeetCore

/// What the library has, found by the names of the catalog. The core compares names as Soulbeet's website does:
/// a remaster is the same song, a live version is not.
struct OwnedMusic: Sendable {
    private var songs: [String: FfiTrack] = [:]
    private var albums: [String: FfiAlbum] = [:]

    init() {}

    /// Takes a while with a large library, so not on the main thread.
    init(songs: [FfiTrack], albums: [FfiAlbum]) {
        for song in songs {
            guard let key = Self.key(artist: song.artistName, title: song.title), self.songs[key] == nil else { continue }
            self.songs[key] = song
        }
        for album in albums {
            guard let key = album.libraryKey, album.songCount > self.albums[key]?.songCount ?? -1 else { continue }
            self.albums[key] = album
        }
    }

    func song(_ song: FfiOnlineTrackMatch) -> FfiTrack? {
        self.song(artist: song.artist, title: song.title)
    }

    func song(artist: String, title: String) -> FfiTrack? {
        Self.key(artist: artist, title: title).flatMap { songs[$0] }
    }

    /// Also when the library has only a song of it.
    func album(_ album: FfiOnlineAlbumMatch) -> FfiAlbum? { album.libraryKey.flatMap { albums[$0] } }

    func hasWhole(_ album: FfiOnlineAlbumMatch) -> Bool {
        guard let mine = self.album(album), mine.songCount > 0 else { return false }
        return mine.songCount >= Int64(album.trackCount ?? 0)
    }

    /// The core makes the same key for songs and albums, but offers it for albums only.
    private static func key(artist: String, title: String) -> String? {
        guard artist.unlessBlank != nil, title.unlessBlank != nil else { return nil }
        return keyedAlbum(
            album: FfiOnlineAlbumMatch(
                id: "", title: title, artist: artist, artistId: nil, releaseDate: nil, coverUrl: nil, mbid: nil,
                releaseTypes: [], trackCount: nil, provider: "deezer", nameKey: nil, libraryKey: nil)
        ).libraryKey
    }
}
