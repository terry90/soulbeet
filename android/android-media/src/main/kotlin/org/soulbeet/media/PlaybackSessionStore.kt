package org.soulbeet.media

import android.net.Uri
import android.util.Log
import androidx.media3.common.MediaItem
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.soulbeet.core.FfiActiveDiscoveryPlay
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient

data class RestoredPlaybackSession(
    val items: List<MediaItem>,
    val startIndex: Int,
    val startPositionMs: Long,
    val sourceLabel: String?,
    val shuffleOrder: List<Int> = emptyList(),
    val continuation: PlaybackContinuation? = null,
)

/** Captured on the player thread. All indices refer to occurrences in the raw queue. */
internal data class SessionSnapshot(
    val queueTrackIds: List<String>,
    val currentIndex: Int,
    val positionMs: Long,
    val isPlaying: Boolean,
    val sourceLabel: String?,
    val shuffleOrder: List<Int> = emptyList(),
    val endlessIndices: List<Int> = emptyList(),
    val pickIndices: List<Int> = emptyList(),
    val activePlay: FfiActiveDiscoveryPlay? = null,
) {
    companion object {
        val CLEARED = SessionSnapshot(emptyList(), 0, 0L, false, null)
    }
}

object PlaybackSessionStore {
    // A service may be destroyed and recreated while its last SQLite write is still running.
    // Order writes at capture time, before dispatch, and keep only immutable data off Main.
    private val writes = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile private var lastSave: Job? = null

    @Synchronized
    internal fun enqueueSave(core: CoreClient, snapshot: SessionSnapshot): Job {
        val previous = lastSave
        val now = System.currentTimeMillis() / 1_000L
        return writes.launch {
            previous?.join()
            try {
                saveSession(
                    core = core,
                    queueTrackIds = snapshot.queueTrackIds,
                    currentIndex = snapshot.currentIndex,
                    positionMs = snapshot.positionMs,
                    isPlaying = snapshot.isPlaying,
                    sourceLabel = snapshot.sourceLabel,
                    nowUnixSec = now,
                    shuffleOrder = snapshot.shuffleOrder,
                    endlessIndices = snapshot.endlessIndices,
                    pickIndices = snapshot.pickIndices,
                    activePlay = snapshot.activePlay,
                )
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.w("PlaybackSessionStore", "Unable to save the playback queue", e)
            }
        }.also { lastSave = it }
    }

    internal suspend fun awaitPendingSave() {
        while (true) {
            val pending = lastSave ?: return
            pending.join()
            if (pending === lastSave) return
        }
    }

    suspend fun saveSession(
        core: CoreClient,
        queueTrackIds: List<String>,
        currentIndex: Int,
        positionMs: Long,
        isPlaying: Boolean,
        sourceLabel: String?,
        nowUnixSec: Long = System.currentTimeMillis() / 1_000L,
        shuffleOrder: List<Int> = emptyList(),
        endlessIndices: List<Int> = emptyList(),
        pickIndices: List<Int> = emptyList(),
        activePlay: FfiActiveDiscoveryPlay? = null,
    ) {
        core.savePlaybackSession(
            FfiPersistedPlaybackSession(
                queueTrackIds = queueTrackIds,
                currentIndex = currentIndex.coerceIn(0, queueTrackIds.lastIndex.coerceAtLeast(0)).toUInt(),
                positionMs = positionMs.coerceAtLeast(0L).toULong(),
                isPlaying = isPlaying,
                sourceLabel = sourceLabel,
                updatedAt = nowUnixSec,
                shuffleOrder = shuffleOrder.map { it.toUInt() },
                endlessIndices = endlessIndices.map { it.toUInt() },
                pickIndices = pickIndices.map { it.toUInt() },
                activePlay = activePlay,
            ),
        )
    }

    /** The cache index can outlive a removed file. Check only files belonging to this queue. */
    internal suspend fun playableOfflineIds(core: CoreClient, queueTrackIds: List<String>): Set<String> {
        val candidates = queueTrackIds.toHashSet()
        val entries = try {
            core.listOfflineTracks()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w("PlaybackSessionStore", "Unable to check downloaded tracks", e)
            return emptySet()
        }
        return entries.asSequence()
            .filter { it.trackId in candidates }
            .filter { it.isPlayableOffline() }
            .mapTo(HashSet()) { it.trackId }
    }

    suspend fun restoreSession(
        core: CoreClient,
        artAuthority: String,
        offlineOnly: Boolean = core.isOfflineOnly(),
        mediaUriResolver: (FfiTrack) -> Uri? = { SoulbeetDataSourceFactory.trackUri(it.id) },
    ): RestoredPlaybackSession? {
        awaitPendingSave()
        val saved = core.loadPlaybackSession() ?: return null
        val ids = saved.queueTrackIds
        if (ids.isEmpty()) return null

        val offlineIds = playableOfflineIds(core, ids)
        val requireLocal = offlineOnly || core.isOfflineOnly()
        val candidates = if (requireLocal) ids.filter { it in offlineIds } else ids
        if (candidates.isEmpty()) return null
        val tracks = core.getTracksByIds(candidates.distinct()).associateBy { it.id }
        val remaining = ids.indices.filter { ids[it] in tracks && (!requireLocal || ids[it] in offlineIds) }
        if (remaining.isEmpty()) return null

        // Prune by occurrence. A song can be both hand-picked and generated.
        val remapped = IntArray(ids.size) { -1 }
        remaining.forEachIndexed { index, raw -> remapped[raw] = index }
        val shuffle = saved.shuffleOrder.map { it.toInt() }.takeIf { order ->
            order.size == ids.size && order.all { it in ids.indices } && order.toSet().size == ids.size
        }
        val playbackOrder = shuffle ?: ids.indices.toList()
        val savedIndex = saved.currentIndex.coerceAtMost(ids.lastIndex.toUInt()).toInt()
        val start = playbackOrder.indexOf(savedIndex)
        // Prefer the next playable song in listening order, then the last playable predecessor.
        val target = (start..playbackOrder.lastIndex).firstOrNull { remapped[playbackOrder[it]] >= 0 }
            ?: (start - 1 downTo 0).first { remapped[playbackOrder[it]] >= 0 }
        val targetRaw = playbackOrder[target]
        val targetTrack = tracks.getValue(ids[targetRaw])
        val position = if (targetRaw == savedIndex) {
            val duration = targetTrack.durationSecs.takeIf { it in 1L..Long.MAX_VALUE / 1_000L }
            saved.positionMs.coerceAtMost((duration?.times(1_000L) ?: Long.MAX_VALUE).toULong()).toLong()
        } else {
            0L
        }

        val generated = saved.endlessIndices.mapTo(HashSet()) { it.toInt() }
        val picks = saved.pickIndices.mapTo(HashSet()) { it.toInt() }
        val albumContext = AutoBrowseTree.inferAlbumContext(remaining.map { tracks.getValue(ids[it]) })
        val items = remaining.map { raw ->
            val track = tracks.getValue(ids[raw])
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = track.id in offlineIds,
                mediaUri = mediaUriResolver(track),
                sourceLabel = saved.sourceLabel,
                isArtCached = AutoBrowseTree.isArtLocallyCached(core, track.coverArtId),
                isAlbumContext = albumContext,
                isEndless = raw in generated,
                isNewPick = raw in picks,
                offlineOnly = requireLocal,
            )
        }

        return RestoredPlaybackSession(
            items = items,
            startIndex = remapped[targetRaw],
            startPositionMs = position,
            continuation = if (targetRaw == savedIndex) PlaybackContinuation(saved.activePlay) else null,
            sourceLabel = saved.sourceLabel,
            shuffleOrder = shuffle?.map { remapped[it] }?.filter { it >= 0 }.orEmpty(),
        )
    }
}
