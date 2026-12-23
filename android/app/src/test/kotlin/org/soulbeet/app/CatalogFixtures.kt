package org.soulbeet.app

import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch

internal fun catalogSong(title: String, artist: String = "Static Harbor", album: String = "Driftwood Codes") =
    FfiOnlineTrackMatch(
        id = title, mbid = "", releaseMbid = null, title = title, artist = artist, artistId = "artist",
        album = album, albumId = "album", durationSecs = 214u, year = 2019u, coverUrl = null,
        variantLabel = null, provider = "deezer",
    )

internal fun catalogAlbum(title: String, artist: String = "Static Harbor") = FfiOnlineAlbumMatch(
    id = "album", title = title, artist = artist, artistId = "artist", releaseDate = "2019-05-10",
    coverUrl = null, mbid = null, releaseTypes = listOf("Album"), trackCount = 3u, provider = "deezer",
)

internal fun catalogArtist(name: String) = FfiOnlineArtistMatch(
    id = "artist", name = name, disambiguation = null, pictureUrl = null, fanCount = 42_500uL,
    mbid = null, provider = "deezer",
)
