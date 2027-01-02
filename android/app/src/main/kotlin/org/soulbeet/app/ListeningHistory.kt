package org.soulbeet.app

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.core.FfiListen
import org.soulbeet.core.FfiResumeTile
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.MediaPlaybackUiState

internal fun List<FfiResumeTile>.homeItems(offlineOnly: Boolean, offlineIds: Set<String>) =
    asSequence().filter { !offlineOnly || it.songId in offlineIds }.take(6).map { tile ->
        val prefix = if (tile.playlist) AutoBrowseTree.PREFIX_PLAYLIST else AutoBrowseTree.PREFIX_ALBUM
        QuickResumeItem(
            id = (if (tile.playlist) "pl:" else "al:") + tile.collectionId,
            title = tile.title,
            subtitle = tile.subtitle,
            coverArtId = tile.coverArtId,
            isOfflineReady = tile.songId in offlineIds,
            containerMediaId = prefix + tile.collectionId,
            isPlaylist = tile.playlist,
            playlistSlug = tile.slug,
            playlistKind = tile.kind,
            songId = tile.songId,
            index = tile.index.toInt(),
            positionMs = if (tile.finishing) 0 else tile.positionMs.toLong(),
            durationMs = tile.durationMs.toLong(),
            finishing = tile.finishing,
        )
    }.toList()

internal fun QuickResumeItem.isCurrent(state: AppUiState): Boolean {
    if (state.isRemoteControlling || finishing || songId != state.playback.currentTrackId) return false
    if (state.playback.currentIndex != index && state.playback.queueTrackIds.getOrNull(index) == songId) return false
    val origin = state.playbackOrigin
    val playlist = when (origin) {
        is PlaybackOrigin.Playlist -> origin.playlistId
        is PlaybackOrigin.Mix -> origin.playlistId ?: "mix:${origin.slug}"
        is PlaybackOrigin.Mood, PlaybackOrigin.NonMix -> null
        PlaybackOrigin.UnknownExternal -> state.playlists.singleOrNull { it.name == state.playback.sourceLabel }?.id
    }
    return if (isPlaylist) id == "pl:$playlist" else playlist == null
}

internal fun QuickResumeItem.target(ids: List<String>): Pair<Int, Long> {
    val slot = if (ids.getOrNull(index) == songId) index else ids.indexOf(songId)
    if (slot < 0) return 0 to 0L
    if (finishing) return (if (slot < ids.lastIndex) slot + 1 else 0) to 0L
    return slot to positionMs
}

internal class ListenSampler {
    private var last: FfiListen? = null
    private var savedAt = 0L

    fun sample(pb: MediaPlaybackUiState, playlistId: String?, now: Long): List<FfiListen> {
        val previous = last
        val id = pb.currentTrackId
        if (pb.isSeekPending || pb.isBuffering) return emptyList()
        val same = previous != null && previous.songId == id && previous.index.toInt() == pb.currentIndex &&
            previous.playlistId == playlistId
        if (!same) savedAt = 0L
        if (id.isNullOrBlank() || pb.isPendingDiscovery || pb.isRemoteControlling ||
            pb.queueTrackMetas.getOrNull(pb.currentIndex)?.isEndless == true ||
            (!pb.isPlaying && !same)
        ) {
            last = null
            return listOfNotNull(previous?.takeIf { it.positionMs >= 3000uL })
        }
        val point = FfiListen(
            songId = id,
            playlistId = playlistId,
            index = pb.currentIndex.coerceAtLeast(0).toUInt(),
            positionMs = pb.positionMs.coerceAtLeast(0).toULong(),
            durationMs = pb.durationMs.coerceAtLeast(0).toULong(),
            playedAtMs = now,
        )
        last = point.takeIf { pb.isPlaying }
        val flush = previous?.takeIf { !same && it.positionMs >= 3000uL }
        if (point.positionMs >= 3000uL && (!pb.isPlaying || savedAt == 0L || now - savedAt >= 15_000L)) {
            savedAt = now
            return listOfNotNull(flush, point)
        }
        return listOfNotNull(flush)
    }
}

// Observe Media3 for the lifetime of the process, including notification and Android Auto playback.
internal class ListeningHistory {
    val revision = MutableStateFlow(0L)
    private var pending: PendingOriginDispatch? = null

    @Synchronized
    fun expect(dispatch: PendingOriginDispatch?) {
        pending = dispatch
    }

    @Synchronized
    private fun resolve(origin: PlaybackOrigin, before: MediaPlaybackUiState, now: MediaPlaybackUiState): PlaybackOrigin {
        val (resolved, next) = reconcilePlaybackOrigin(origin, pending, before, now)
        pending = next
        return resolved
    }

    fun observe(scope: CoroutineScope) {
        scope.launch {
            var sampler = ListenSampler()
            var previous = MediaPlaybackUiState()
            var origin: PlaybackOrigin = PlaybackOrigin.UnknownExternal
            var owner: org.soulbeet.corebindings.CoreClient? = null
            var playlistId: String? = null
            SoulbeetMediaRepository.shared.playbackState.collect { pb ->
                val client = SoulbeetCoreProvider.getOrNull()
                if (client !== owner) {
                    sampler = ListenSampler()
                    previous = MediaPlaybackUiState()
                    origin = PlaybackOrigin.UnknownExternal
                    playlistId = null
                    owner = client
                }
                if (client == null) return@collect
                val next = resolve(origin, previous, pb)
                if (next != origin || previous.sourceLabel != pb.sourceLabel || previous.queueTrackIds != pb.queueTrackIds) {
                    playlistId = when (next) {
                        is PlaybackOrigin.Playlist -> next.playlistId
                        is PlaybackOrigin.Mix -> next.playlistId ?: "mix:${next.slug}"
                        is PlaybackOrigin.Mood, PlaybackOrigin.NonMix -> null
                        PlaybackOrigin.UnknownExternal -> pb.sourceLabel?.let { name ->
                            runCatching { client.listPlaylists().singleOrNull { it.name == name }?.id }.getOrNull()
                        }
                    }
                }
                previous = pb
                origin = next
                val updates = sampler.sample(pb, playlistId, System.currentTimeMillis())
                if (updates.isEmpty() || client !== SoulbeetCoreProvider.getOrNull()) return@collect
                for (point in updates) runCatching { client.recordListen(point) }
                revision.update { it + 1 }
                if (!pb.offlineOnly) scope.launch { runCatching { client.syncResumePoints() } }
            }
        }
    }
}
