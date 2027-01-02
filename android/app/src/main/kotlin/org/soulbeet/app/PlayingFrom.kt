package org.soulbeet.app

import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.core.FfiAlbum
import org.soulbeet.media.MediaPlaybackUiState

// A Play button pauses what it started, and goes on with it at the same place. "Holds" is also true
// while the music is paused. What another device plays has no mix and no album here, only its song.

/** Where the queue came from. Music from the car, or from before this screen was there, has only its name. */
internal val AppUiState.startedFrom: PlaybackOrigin
    get() {
        val unknown = PlaybackOrigin.UnknownExternal
        listOf(playbackOrigin, queueOrigin).firstOrNull { it != unknown }?.let { return it }
        val name = playback.sourceLabel ?: return unknown
        val playlist = resolveLoadedPlaylistId(playback.currentTrackId, unknown, name, contextualMixes, playlists)
        val mix = resolveLoadedMixSlug(playback.currentTrackId, unknown, name, contextualMixes, playlists)
        val mood = moodNames[name.withoutSoftHyphens()]
        return when {
            playlist != null -> PlaybackOrigin.Playlist(playlist, mix)
            mix != null -> PlaybackOrigin.Mix(mix)
            mood != null && playlists.none { it.name.equals(name, ignoreCase = true) } -> PlaybackOrigin.Mood(mood)
            else -> unknown
        }
    }

/** The car shows the names without the places where they may break. */
internal fun String.withoutSoftHyphens() = replace("\u00ad", "")

/**
 * The next song of the same queue, also one that was added to it. Other music brings its queue first, while the
 * song from before is still shown. A radio keeps that song in its queue, so only its name tells.
 */
internal fun MediaPlaybackUiState.goesOnFrom(before: MediaPlaybackUiState): Boolean =
    queueTrackIds == before.queueTrackIds && currentIndex != before.currentIndex &&
        before.queueTrackIds.getOrNull(before.currentIndex) == before.currentTrackId &&
        !sourceLabel.orEmpty().endsWith(" Radio")

// When the phone loses its connection, a song row starts local playback even if the last
// snapshot from the remote player still shows that song.
internal fun AppUiState.holdsSong(id: String?): Boolean =
    id != null && reach != Reach.NOBODY && effectivePlayback.currentTrackId == id

internal fun AppUiState.playsSong(id: String?): Boolean = holdsSong(id) && effectivePlayback.playsSong

internal fun AppUiState.holdsMix(mix: ContextualMixUi): Boolean {
    if (!isActiveMixSlug(loadedMixSlug, mix.slug)) return false
    val loaded = when (val origin = startedFrom) {
        is PlaybackOrigin.Mix -> origin.playlistId
        is PlaybackOrigin.Playlist -> origin.playlistId
        else -> null
    }
    // Another mix can have the same picture, and with it the same slug.
    return loaded == null || mix.navidromePlaylistId.isNullOrBlank() || loaded == mix.navidromePlaylistId
}

internal fun AppUiState.playsMix(mix: ContextualMixUi): Boolean = playback.playsSong && holdsMix(mix)

/** The queue has the name of the album, and its song is one of it. */
internal fun AppUiState.holdsAlbum(album: FfiAlbum?): Boolean {
    if (album == null || isRemoteControlling) return false
    val isAlone = playbackOrigin == PlaybackOrigin.NonMix || playbackOrigin == PlaybackOrigin.UnknownExternal
    val song = queueTracks.getOrNull(playback.currentIndex)?.takeIf { it.id == playback.currentTrackId }
    return isAlone && song?.albumId == album.id && playback.sourceLabel.equals(album.name.trim(), ignoreCase = true)
}

internal fun AppUiState.playsAlbum(album: FfiAlbum?): Boolean = playback.playsSong && holdsAlbum(album)

internal fun AppUiState.holdsMood(id: String): Boolean =
    !isRemoteControlling && playback.currentTrackId != null && startedFrom == PlaybackOrigin.Mood(id)
