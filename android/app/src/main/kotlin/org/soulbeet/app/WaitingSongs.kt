package org.soulbeet.app

import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiWaiting

/** The songs and albums that wait until their listener picks a source, as the server lists them. */
internal val FfiTransferSnapshot?.waiting: List<FfiWaiting> get() = this?.groups.orEmpty().mapNotNull { it.waiting }

/** Its key among the states of what is acquired. */
internal val FfiWaiting.key: String
    get() = when (val of = target) {
        is FfiPickTarget.Song -> acquireTrackKey(of.recordingMbid, of.artist, of.title, of.album)
        is FfiPickTarget.Album -> albumDownloadKey(of.asMatch(nameKey))
        is FfiPickTarget.Words -> jobId
    }

internal val FfiWaiting.title: String
    get() = when (val of = target) {
        is FfiPickTarget.Song -> of.title
        is FfiPickTarget.Album -> of.title
        is FfiPickTarget.Words -> of.text
    }

/** With [nameKey] it is found among the songs that are on their way. */
internal fun FfiPickTarget.Song.asMatch(nameKey: String?) = FfiOnlineTrackMatch(
    id = "",
    mbid = recordingMbid.orEmpty(),
    releaseMbid = null,
    title = title,
    artist = artist,
    artistId = null,
    album = album.orEmpty(),
    albumId = null,
    durationSecs = seconds ?: 0u,
    year = null,
    coverUrl = null,
    variantLabel = null,
    provider = "",
    nameKey = nameKey,
    key = key,
    disc = disc,
    position = position,
)

internal fun FfiPickTarget.Album.asMatch(key: String?) = FfiOnlineAlbumMatch(
    id = id,
    title = title,
    artist = artist,
    artistId = null,
    releaseDate = null,
    coverUrl = null,
    mbid = null,
    releaseTypes = emptyList(),
    trackCount = null,
    provider = "",
    nameKey = key,
)

/** The song that was asked for since the app started and waits as [listed], with its key. */
internal fun AppUiState.choiceOf(listed: FfiWaiting, key: String): Pair<String, TrackAcquireState.NeedsManualChoice>? =
    trackAcquireStates.firstNotNullOfOrNull { (known, song) ->
        (song as? TrackAcquireState.NeedsManualChoice)
            ?.takeIf { known == key || it.request.jobId == listed.jobId }
            ?.let { known to it }
    }

/**
 * Without the choices of [gone], which were made on another device or are over. A choice the server
 * never listed stays.
 */
internal fun AppUiState.withoutChoices(gone: List<FfiWaiting>): AppUiState {
    if (gone.isEmpty()) return this
    val songs = trackAcquireStates.filterNot { (key, song) ->
        song is TrackAcquireState.NeedsManualChoice && gone.any { it.jobId == song.request.jobId || it.key == key }
    }
    val albums = albumDownloadStates.filterNot { (key, album) ->
        album is AlbumDownloadState.NeedsManualChoice && gone.any { it.key == key }
    }
    return copy(trackAcquireStates = songs, albumDownloadStates = albums)
}
