package org.soulbeet.app

import org.soulbeet.core.FfiTrack
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.QueueTrackMeta

internal fun queueTrack(title: String, seconds: Long = 227L, isDiscovery: Boolean = false) = FfiTrack(
    id = title.lowercase(), title = title, artistId = "hollow-pines", artistName = "Hollow Pines",
    albumId = "night-garden", albumName = "Night Garden", trackNumber = 1L, discNumber = 1L,
    durationSecs = seconds, year = 2024, genre = null, coverArtId = null, sizeBytes = null, bitRate = null,
    suffix = "flac", contentType = "audio/flac", path = null, starred = false, userRating = 0L,
    playCount = 0L, lastPlayedAt = null, musicbrainzId = null, isDiscovery = isDiscovery,
    rgTrackGain = null, rgAlbumGain = null, rgTrackPeak = null, rgAlbumPeak = null, updatedAt = 0L,
)

/** The songs of [endless] follow the others. [playing] is a place in the list. */
internal fun queueState(
    titles: List<String>,
    playing: Int,
    endless: Set<String> = emptySet(),
    shuffleOrder: List<Int> = emptyList(),
): AppUiState {
    val tracks = titles.map { queueTrack(it, isDiscovery = it in endless) }
    return AppUiState(
        queueTracks = tracks,
        shuffleEnabled = shuffleOrder.isNotEmpty(),
        playback = MediaPlaybackUiState(
            currentTrackId = tracks.getOrNull(playing)?.id,
            title = titles.getOrElse(playing) { "" },
            isPlaying = true,
            endlessEnabled = true,
            queueTrackIds = tracks.map { it.id },
            queueTrackMetas = tracks.map {
                QueueTrackMeta(it.id, isEndless = it.title in endless, reasonLabel = "Similar sound".takeIf { _ -> it.title in endless })
            },
            shuffleOrder = shuffleOrder,
            currentIndex = playing,
        ),
    )
}
