package org.soulbeet.media

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.provider.MediaStore
import androidx.annotation.OptIn
import androidx.annotation.StringRes
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.source.ShuffleOrder.DefaultShuffleOrder
import androidx.media3.extractor.DefaultExtractorsFactory
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaConstants
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionCommands
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asExecutor
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.guava.future
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.yield
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessRequest
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessTrack
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiVoiceMatchKind
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.random.Random

/**
 * Hydrated queue resolution result produced for Media3 `onSetMediaItems` / voice playback.
 */
internal data class HydratedQueueResult(
    val items: List<MediaItem>,
    val startIndex: Int,
    val startPositionMs: Long,
    val shuffleOrder: List<Int> = emptyList(),
    val isResumption: Boolean = false,
    val continuation: PlaybackContinuation? = null,
    val shuffleEnabled: Boolean? = null,
)

internal data class PendingPinnedShuffle(
    val generation: Long,
    val startIndex: Int,
    val expectedItemCount: Int,
)

internal enum class PendingPinnedShuffleDecision {
    NONE,
    CLEAR_STALE,
    DEFER,
    APPLY,
}

internal fun evaluatePendingPinnedShuffle(
    pending: PendingPinnedShuffle?,
    currentGeneration: Long,
    timelineChangeReason: Int,
    currentMediaItemCount: Int,
): PendingPinnedShuffleDecision {
    if (pending == null) return PendingPinnedShuffleDecision.NONE
    if (pending.generation != currentGeneration) return PendingPinnedShuffleDecision.CLEAR_STALE
    return if (
        timelineChangeReason == Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED &&
        currentMediaItemCount == pending.expectedItemCount &&
        currentMediaItemCount > 0
    ) {
        PendingPinnedShuffleDecision.APPLY
    } else {
        PendingPinnedShuffleDecision.DEFER
    }
}

@OptIn(UnstableApi::class)
internal fun deduplicateUpcomingItems(
    newItems: List<MediaItem>,
    activeTrackId: String?,
): List<MediaItem> {
    if (newItems.isEmpty()) return emptyList()
    val excluded = activeTrackId?.takeIf { it.isNotBlank() }
    val seen = HashSet<String>(newItems.size)
    return buildList(newItems.size) {
        for (item in newItems) {
            val id = AutoBrowseTree.resolveTrackId(item)
            if (id.isNotBlank()) {
                if (id == excluded || !seen.add(id)) continue
            }
            add(item)
        }
    }
}

/**
 * Enqueues [items] as "Play Next" on [player].
 *
 * When the queue is empty, explicitly disables [Player.setPlayWhenReady] before [Player.prepare]
 * so queuing on an empty, ended, or cleared queue never auto-starts playback, and applies
 * sequential shuffle order (`0 until items.size`) when shuffle is enabled so multi-track shared
 * albums retain exact track order.
 */
internal fun isTrackActionCurrent(
    action: String,
    displayed: TrackActionBindings,
    activeButtons: TrackActionBindings,
    activeContextGeneration: Long,
    currentTrackId: String?,
    transportIntent: TransportIntent,
    radioRequest: Long,
): Boolean {
    val target = displayed.context ?: return false
    if (displayed !== activeButtons || !displayed.active || displayed.generation != activeContextGeneration) {
        return false
    }
    if (action == AutoCustomActions.ACTION_START_RADIO && !transportIntent.isCurrent(radioRequest)) {
        return false
    }
    return currentTrackId == target.trackId
}

internal fun canEnqueueTrackAction(
    action: String,
    displayed: TrackActionBindings,
    transportIntent: TransportIntent,
    radioRequest: Long,
): Boolean = displayed.active &&
    (action != AutoCustomActions.ACTION_START_RADIO || transportIntent.isCurrent(radioRequest))

@OptIn(UnstableApi::class)
internal fun enqueueNextOnPlayer(
    player: Player,
    items: List<MediaItem>,
    applyShuffleOrder: (IntArray) -> Unit,
) {
    if (items.isEmpty()) return
    if (player.mediaItemCount == 0) {
        player.playWhenReady = false
        player.setMediaItems(items, 0, 0L)
        if (player.shuffleModeEnabled) {
            applyShuffleOrder(IntArray(items.size) { it })
        }
        player.prepare()
    } else {
        if (player.playbackState == Player.STATE_ENDED) {
            player.playWhenReady = false
        }
        val curIdx = player.currentMediaItemIndex
        val insertAt = (curIdx + 1).coerceIn(0, player.mediaItemCount)
        val oldOrder = if (player.shuffleModeEnabled) {
            ShuffleOrderHelper.extractShuffleOrder(player)
        } else {
            null
        }
        player.addMediaItems(insertAt, items)
        if (oldOrder != null && player.shuffleModeEnabled) {
            val newOrder = ShuffleOrderHelper.insertAfterCurrent(
                oldOrder = oldOrder,
                insertRawIndex = insertAt,
                insertCount = items.size,
                currentRawIndex = curIdx,
            )
            applyShuffleOrder(newOrder)
        }
    }
}

/**
 * Enqueues [items] as "Add to Queue" on [player].
 *
 * When the queue is empty, explicitly disables [Player.setPlayWhenReady] before [Player.prepare]
 * so queuing on an empty, ended, or cleared queue never auto-starts playback, and applies
 * sequential shuffle order (`0 until items.size`) when shuffle is enabled so multi-track shared
 * albums retain exact track order.
 */
@OptIn(UnstableApi::class)
internal fun enqueueLastOnPlayer(
    player: Player,
    items: List<MediaItem>,
    applyShuffleOrder: (IntArray) -> Unit,
) {
    if (items.isEmpty()) return
    if (player.mediaItemCount == 0) {
        player.playWhenReady = false
        player.setMediaItems(items, 0, 0L)
        if (player.shuffleModeEnabled) {
            applyShuffleOrder(IntArray(items.size) { it })
        }
        player.prepare()
    } else {
        if (player.playbackState == Player.STATE_ENDED) {
            player.playWhenReady = false
        }
        val curIdx = player.currentMediaItemIndex
        val countBefore = player.mediaItemCount
        val searchStart = if (curIdx in 0 until countBefore) curIdx + 1 else 0
        val firstLinearEndless = (searchStart until countBefore).firstOrNull { idx ->
            AutoBrowseTree.isEndlessFromExtras(
                player.getMediaItemAt(idx).mediaMetadata.extras,
            )
        }
        val insertAt = firstLinearEndless ?: countBefore
        val oldOrder = if (player.shuffleModeEnabled) {
            ShuffleOrderHelper.extractShuffleOrder(player)
        } else {
            null
        }
        player.addMediaItems(insertAt, items)
        if (oldOrder != null && player.shuffleModeEnabled) {
            val newOrder = ShuffleOrderHelper.insertBeforeEndless(
                oldOrder = oldOrder,
                insertRawIndex = insertAt,
                insertCount = items.size,
                currentRawIndex = curIdx,
                isEndlessAtNewRaw = { rawIdx ->
                    rawIdx in 0 until player.mediaItemCount &&
                        AutoBrowseTree.isEndlessFromExtras(
                            player.getMediaItemAt(rawIdx).mediaMetadata.extras,
                        )
                },
            )
            applyShuffleOrder(newOrder)
        }
    }
}

/**
 * Thread-safe bounded LRU cache for Android Auto `onSearch` -> `onGetSearchResult` queries,
 * keyed by `(normalizedQuery, offlineOnly)`.
 */
internal class BoundedSearchCache(
    private val maxEntries: Int = MAX_SEARCH_CACHE_ENTRIES,
) {
    private val map = object : LinkedHashMap<Pair<String, Boolean>, List<MediaItem>>(maxEntries, 0.75f, true) {
        override fun removeEldestEntry(
            eldest: MutableMap.MutableEntry<Pair<String, Boolean>, List<MediaItem>>?,
        ): Boolean = size > maxEntries
    }

    @Synchronized
    fun get(normalizedQuery: String, offlineOnly: Boolean): List<MediaItem>? =
        map[normalizedQuery to offlineOnly]

    @Synchronized
    fun put(normalizedQuery: String, offlineOnly: Boolean, items: List<MediaItem>) {
        map[normalizedQuery to offlineOnly] = items
    }

    @Synchronized
    fun clear() {
        map.clear()
    }

    @Synchronized
    fun size(): Int = map.size

    companion object {
        const val MAX_SEARCH_CACHE_ENTRIES: Int = 16
    }
}

/**
 * Single-flight, cooldown-guarded coordinator for background Android Auto contextual mix
 * staleness refreshes. Never blocks `onGetChildren`; runs asynchronously and notifies the
 * head unit only when SQLite mixes actually changed.
 */
internal class AutoMixesRefreshCoordinator(
    private val minIntervalMs: Long = DEFAULT_COOLDOWN_MS,
    private val clockMs: () -> Long = { SystemClock.elapsedRealtime() },
    private val isOnline: () -> Boolean,
    private val onNotifyChildrenChanged: suspend (parentId: String, itemCount: Int) -> Unit,
) {
    private val inFlight = AtomicBoolean(false)
    private val lastAttemptMs = AtomicLong(Long.MIN_VALUE)

    suspend fun maybeRefresh(
        core: CoreClient,
        offlineOnly: Boolean = false,
    ): Boolean {
        if (offlineOnly || core.isOfflineOnly() || !isOnline()) {
            return false
        }
        val nowMs = clockMs()
        val prevMs = lastAttemptMs.get()
        if (prevMs != Long.MIN_VALUE && nowMs - prevMs < minIntervalMs) {
            return false
        }
        if (!inFlight.compareAndSet(false, true)) {
            return false
        }
        try {
            val checkNowMs = clockMs()
            val checkPrevMs = lastAttemptMs.get()
            if (checkPrevMs != Long.MIN_VALUE && checkNowMs - checkPrevMs < minIntervalMs) {
                return false
            }
            lastAttemptMs.set(checkNowMs)

            val refreshed = try {
                core.syncContextualMixesIfStale(force = false)
            } catch (ce: CancellationException) {
                throw ce
            } catch (_: Exception) {
                false
            }
            if (!refreshed) {
                return false
            }

            val effectiveOffline = core.isOfflineOnly()
            val forYouCount = try {
                core.autoChildrenWithOffline(AutoBrowseTree.TAB_FOR_YOU, effectiveOffline).size
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                return false
            }
            val playlistsCount = try {
                core.autoChildrenWithOffline(AutoBrowseTree.TAB_PLAYLISTS, effectiveOffline).size
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                return false
            }

            onNotifyChildrenChanged(AutoBrowseTree.TAB_FOR_YOU, forYouCount)
            onNotifyChildrenChanged(AutoBrowseTree.TAB_PLAYLISTS, playlistsCount)
            return true
        } finally {
            inFlight.set(false)
        }
    }

    companion object {
        const val DEFAULT_COOLDOWN_MS: Long = 60_000L
    }
}

/**
 * Pure, testable helpers for headless Endless playback tracking, shuffle-aware remaining track
 * counting, early-skip detection, and failure backoff.
 */
@OptIn(UnstableApi::class)
internal object EndlessQueueHelper {
    const val MAX_RECENT_IDS: Int = 10
    const val MAX_SESSION_HISTORY: Int = 100
    const val EARLY_SKIP_MAX_MS: Long = 30_000L
    const val EARLY_SKIP_MIN_DURATION_MS: Long = 5_000L
    const val EARLY_SKIP_RATIO: Double = 0.30
    const val BASE_FAILURE_BACKOFF_MS: Long = 5_000L
    const val MAX_FAILURE_BACKOFF_MS: Long = 60_000L

    /**
     * Counts how many tracks remain after `player.currentMediaItemIndex`, honoring ExoPlayer's
     * active shuffle order when `shuffleModeEnabled` is true.
     */
    fun countRemainingTracks(player: Player): Int {
        val count = player.mediaItemCount
        if (count <= 0) return 0
        val currentIndex = player.currentMediaItemIndex
        if (currentIndex !in 0 until count) return 0
        if (!player.shuffleModeEnabled) {
            return (count - 1 - currentIndex).coerceAtLeast(0)
        }
        val timeline = player.currentTimeline
        if (timeline.isEmpty) return 0
        var remaining = 0
        var cursor = currentIndex
        while (remaining < count) {
            val next = timeline.getNextWindowIndex(
                cursor,
                Player.REPEAT_MODE_OFF,
                /* shuffleModeEnabled = */ true,
            )
            if (next == C.INDEX_UNSET) break
            remaining++
            cursor = next
        }
        return remaining
    }

    /**
     * Collects queue indices of upcoming unplayed Endless items after `player.currentMediaItemIndex`,
     * sorted descending for safe in-place removal.
     *
     * When `shuffleModeEnabled` is true, walks `player.currentTimeline.getNextWindowIndex` in
     * active shuffle order so already-played Endless items at higher raw indices are kept while
     * upcoming shuffled Endless items at any index are collected.
     */
    fun collectUnplayedEndlessIndicesDescending(player: Player): List<Int> {
        val count = player.mediaItemCount
        if (count <= 0) return emptyList()
        val currentIdx = player.currentMediaItemIndex
        val indices = mutableListOf<Int>()
        if (player.shuffleModeEnabled && currentIdx in 0 until count) {
            val timeline = player.currentTimeline
            if (timeline.isEmpty) return emptyList()
            val visited = HashSet<Int>(count)
            var cursor = currentIdx
            while (visited.size < count) {
                val next = timeline.getNextWindowIndex(
                    cursor,
                    Player.REPEAT_MODE_OFF,
                    /* shuffleModeEnabled = */ true,
                )
                if (next == C.INDEX_UNSET || !visited.add(next)) break
                if (next in 0 until count) {
                    val item = player.getMediaItemAt(next)
                    if (AutoBrowseTree.isEndlessFromExtras(item.mediaMetadata.extras)) {
                        indices.add(next)
                    }
                }
                cursor = next
            }
        } else {
            val startIndex = if (currentIdx in 0 until count) currentIdx + 1 else 0
            for (i in startIndex until count) {
                val item = player.getMediaItemAt(i)
                if (AutoBrowseTree.isEndlessFromExtras(item.mediaMetadata.extras)) {
                    indices.add(i)
                }
            }
        }
        indices.sortDescending()
        return indices
    }

    /**
     * Returns `true` when a user-initiated seek transition leaves a track before
     * `min(30s, 30% of duration)` on tracks longer than 5 seconds.
     */
    fun isEarlySkip(
        transitionReason: Int,
        prevPositionMs: Long,
        prevDurationMs: Long,
    ): Boolean {
        if (transitionReason != Player.MEDIA_ITEM_TRANSITION_REASON_SEEK) return false
        if (prevDurationMs <= EARLY_SKIP_MIN_DURATION_MS) return false
        val thresholdMs = minOf(EARLY_SKIP_MAX_MS, (prevDurationMs * EARLY_SKIP_RATIO).toLong())
        return prevPositionMs.coerceAtLeast(0L) < thresholdMs
    }

    /**
     * Exponential retry cooldown on empty results or errors so Endless never spin-loops.
     */
    fun computeBackoffMs(consecutiveFailures: Int): Long {
        if (consecutiveFailures <= 0) return 0L
        val shift = (consecutiveFailures - 1).coerceIn(0, 4)
        return (BASE_FAILURE_BACKOFF_MS shl shift).coerceAtMost(MAX_FAILURE_BACKOFF_MS)
    }

    fun recordBoundedRecent(
        deque: ArrayDeque<String>,
        trackId: String,
        maxSize: Int = MAX_RECENT_IDS,
    ) {
        val clean = trackId.trim()
        if (clean.isEmpty()) return
        deque.remove(clean)
        deque.addFirst(clean)
        while (deque.size > maxSize) {
            deque.removeLast()
        }
    }

    fun recordBoundedHistory(
        history: LinkedHashSet<String>,
        trackId: String,
        maxSize: Int = MAX_SESSION_HISTORY,
    ) {
        val clean = trackId.trim()
        if (clean.isEmpty()) return
        if (history.contains(clean)) {
            history.remove(clean)
        }
        history.add(clean)
        val iter = history.iterator()
        while (history.size > maxSize && iter.hasNext()) {
            iter.next()
            iter.remove()
        }
    }

    /**
     * Builds the deduplicated `excludeSongIds` list for an Endless refill request, merging the
     * active queue, session play history, and any tracks currently staged inside the 5-second
     * non-blocking Undo drop window.
     */
    fun buildExcludeSongIds(
        currentQueueIds: Collection<String>,
        sessionHistoryIds: Collection<String>,
        pendingDropTrackIds: Collection<String>,
    ): List<String> = LinkedHashSet<String>(
        currentQueueIds.size + sessionHistoryIds.size + pendingDropTrackIds.size,
    ).apply {
        currentQueueIds.forEach { id -> if (id.isNotBlank()) add(id) }
        sessionHistoryIds.forEach { id -> if (id.isNotBlank()) add(id) }
        pendingDropTrackIds.forEach { id -> if (id.isNotBlank()) add(id) }
    }.toList()

    /**
     * Capture the queue's scope on the player thread. A car can request downloads only
     * while the phone stays online. Discard results if the scope changes during IO
     * or becomes unavailable (the player or account changed).
     */
    suspend fun loadRefillItems(
        core: CoreClient,
        request: FfiEndlessRequest,
        artAuthority: String,
        offlinePlayback: () -> Boolean?,
    ): List<MediaItem>? {
        fun localOnly() = offlinePlayback()?.let { it || core.isOfflineOnly() }
        val offline = localOnly() ?: return null
        val items = withContext(Dispatchers.IO) {
            val tracks = try {
                core.endlessNextWithOffline(request, offline).tracks
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                emptyList()
            }
            mapTracks(
                core = core,
                tracks = filterFreshEndlessTracks(tracks, request.excludeSongIds.toHashSet(), emptySet()),
                isEndless = true,
                sourceLabelOverride = "Endless",
                artAuthority = artAuthority,
                offlineOnly = offline,
            )
        }
        return items.takeIf { localOnly() == offline }
    }

    suspend fun mapTracks(
        core: CoreClient,
        tracks: List<FfiEndlessTrack>,
        isEndless: Boolean,
        sourceLabelOverride: String?,
        artAuthority: String,
        offlineOnly: Boolean,
    ): List<MediaItem> {
        if (tracks.isEmpty()) return emptyList()
        val ids = tracks.map { it.songId }
        val offlineIds = PlaybackSessionStore.playableOfflineIds(core, ids)
        val localById = runCatching { core.getTracksByIds(ids) }
            .getOrDefault(emptyList())
            .associateBy { it.id }

        return tracks.mapNotNull { et ->
            if (offlineOnly && et.songId !in offlineIds) return@mapNotNull null
            val track = localById[et.songId] ?: AutoBrowseTree.endlessTrackToFfiTrack(et)
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                offlineOnly = offlineOnly,
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabelOverride,
                isArtCached = AutoBrowseTree.isArtLocallyCached(core, track.coverArtId),
                isEndless = isEndless,
                reasonLabel = et.reasonLabel.takeIf { it.isNotBlank() },
            )
        }
    }

    /**
     * Filters candidate Endless tracks returned by the server/core, dropping blank IDs, tracks
     * already present in the live queue, and tracks currently staged inside the 5-second Undo
     * drop window.
     */
    fun filterFreshEndlessTracks(
        tracks: List<FfiEndlessTrack>,
        existingQueueIds: Set<String>,
        pendingDropTrackIds: Set<String>,
    ): List<FfiEndlessTrack> = tracks.filter { track ->
        val id = track.songId
        id.isNotBlank() && id !in existingQueueIds && id !in pendingDropTrackIds
    }
}

/**
 * Pure/testable queue hydration, voice playback, and container-item resolution helpers shared
 * by [SoulbeetMediaLibraryService] and JVM unit tests.
 */
@OptIn(UnstableApi::class)
internal object MediaLibraryResolver {

    private const val MAX_RADIO_QUEUE_SIZE: Int = 50

    /**
     * Resolves any browse or track [mediaId] for Media3 `onGetItem`, supporting root, recent root,
     * 4 tabs, known folders, playlists, albums, artists, radio seeds, and contextual/bare tracks.
     */
    suspend fun resolveItemById(
        core: CoreClient,
        mediaId: String,
        artAuthority: String,
        packageName: String? = null,
        context: Context? = null,
    ): MediaItem? {
        val offlineOnly = AutoBrowseTree.isOfflineId(mediaId) || core.isOfflineOnly()
        val resolved = resolveBrowseItem(
            core = core,
            mediaId = AutoBrowseTree.unscopedId(mediaId),
            artAuthority = artAuthority,
            packageName = packageName,
            offlineOnly = offlineOnly,
            context = context,
        ) ?: return null
        // onGetItem must round-trip the exact ID even when mapping full track metadata.
        return if (resolved.mediaId == mediaId) resolved else resolved.buildUpon().setMediaId(mediaId).build()
    }

    private suspend fun resolveBrowseItem(
        core: CoreClient,
        mediaId: String,
        artAuthority: String,
        packageName: String?,
        offlineOnly: Boolean,
        context: Context? = null,
    ): MediaItem? {
        if (mediaId == AutoBrowseTree.ROOT_ID) return AutoBrowseTree.rootMediaItem()
        if (mediaId == AutoBrowseTree.RECENT_ROOT_ID) return AutoBrowseTree.recentRootMediaItem(context)

        if (context != null) {
            StarredAction.entries.firstOrNull { it.id == mediaId }?.let { return it.item(context) }
        }
        core.autoRootTabs().firstOrNull { it.id == mediaId }?.let { tab ->
            return AutoBrowseTree.mapNode(tab, artAuthority, packageName = packageName)
        }

        AutoTrackRange.parse(mediaId)?.let { return it.item() }
        val parents = when {
            mediaId.startsWith("lib:") -> listOf(AutoBrowseTree.TAB_LIBRARY)
            mediaId.startsWith(AutoBrowseTree.PREFIX_AZ) ||
                mediaId.startsWith(AutoBrowseTree.PREFIX_AZ_ALBUM) -> {
                // A dense letter range nests pairs of offset/count segments under its bucket.
                val parent = if (mediaId.count { it == ':' } >= 3) {
                    mediaId.substringBeforeLast(':').substringBeforeLast(':')
                } else {
                    AutoBrowseTree.TAB_LIBRARY
                }
                listOf(parent)
            }
            mediaId.startsWith("for_you:") -> listOf(AutoBrowseTree.TAB_FOR_YOU)
            mediaId.startsWith(AutoBrowseTree.PREFIX_PLAYLIST) ->
                listOf(AutoBrowseTree.TAB_PLAYLISTS, AutoBrowseTree.TAB_FOR_YOU)
            mediaId == AutoBrowseTree.RADIO_SHUFFLE ||
                mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_MOOD) ||
                mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_GENRE) -> listOf(AutoBrowseTree.TAB_RADIO)
            else -> emptyList()
        }
        // Use the same title, availability counts, sleeve and badges as the visible row.
        for (parent in parents) {
            val node = runCatching { core.autoChildrenWithOffline(parent, offlineOnly) }
                .getOrDefault(emptyList()).firstOrNull { it.id == mediaId } ?: continue
            return AutoBrowseTree.mapNode(
                node = node,
                artAuthority = artAuthority,
                packageName = packageName,
                isArtCached = AutoBrowseTree.isArtLocallyCached(core, node.coverArtId),
            )
        }

        if (mediaId.startsWith(AutoBrowseTree.PREFIX_PLAYLIST)) {
            val playlistId = mediaId.removePrefix(AutoBrowseTree.PREFIX_PLAYLIST)
            val playlist = runCatching { core.listPlaylists() }
                .getOrDefault(emptyList())
                .firstOrNull { it.id == playlistId }
            if (playlist != null) {
                val artworkUri = playlist.coverArtId?.takeIf { it.isNotBlank() }?.let { cid ->
                    CoverArtContentProvider.uriFor(
                        authority = artAuthority,
                        coverArtId = cid,
                        fallbackKind = "playlist",
                        fallbackSeed = playlist.name,
                        isCached = AutoBrowseTree.isArtLocallyCached(core, cid),
                    )
                } ?: CoverArtContentProvider.tileUriFor(artAuthority, "playlist", playlist.name)
                val metadata = MediaMetadata.Builder()
                    .setTitle(playlist.name)
                    .setDisplayTitle(playlist.name)
                    .setSubtitle("${playlist.songCount} tracks")
                    .setIsBrowsable(true)
                    .setIsPlayable(true)
                    .setMediaType(MediaMetadata.MEDIA_TYPE_PLAYLIST)
                    .setArtworkUri(artworkUri)
                    .build()
                return MediaItem.Builder()
                    .setMediaId(mediaId)
                    .setMediaMetadata(metadata)
                    .build()
            }
            return null
        }

        if (mediaId.startsWith(AutoBrowseTree.PREFIX_ALBUM)) {
            val albumId = mediaId.removePrefix(AutoBrowseTree.PREFIX_ALBUM)
            val album = runCatching { core.getAlbum(albumId) }.getOrNull() ?: return null
            val artUri = album.coverArtId?.takeIf { it.isNotBlank() }?.let { cid ->
                CoverArtContentProvider.uriFor(
                    authority = artAuthority,
                    coverArtId = cid,
                    fallbackKind = "album",
                    fallbackSeed = album.name,
                    isCached = AutoBrowseTree.isArtLocallyCached(core, cid),
                )
            } ?: CoverArtContentProvider.tileUriFor(artAuthority, "album", album.name)
            val metadata = MediaMetadata.Builder()
                .setTitle(album.name)
                .setDisplayTitle(album.name)
                .setArtist(album.artistName)
                .setSubtitle(album.artistName)
                .setIsBrowsable(true)
                .setIsPlayable(true)
                .setMediaType(MediaMetadata.MEDIA_TYPE_ALBUM)
                .setArtworkUri(artUri)
                .build()
            return MediaItem.Builder()
                .setMediaId(mediaId)
                .setMediaMetadata(metadata)
                .build()
        }

        if (mediaId.startsWith(AutoBrowseTree.PREFIX_ARTIST) ||
            mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_ARTIST)
        ) {
            val isRadio = mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_ARTIST)
            val artistId = mediaId
                .removePrefix(AutoBrowseTree.PREFIX_RADIO_ARTIST)
                .removePrefix(AutoBrowseTree.PREFIX_ARTIST)
            val artist = runCatching { core.getArtist(artistId) }.getOrNull() ?: return null
            val artUri = artist.coverArtId?.takeIf { it.isNotBlank() }?.let { cid ->
                CoverArtContentProvider.uriFor(
                    authority = artAuthority,
                    coverArtId = cid,
                    fallbackKind = "artist",
                    fallbackSeed = artist.name,
                    isCached = AutoBrowseTree.isArtLocallyCached(core, cid),
                )
            } ?: CoverArtContentProvider.tileUriFor(artAuthority, "artist", artist.name)
            val metadata = MediaMetadata.Builder()
                .setTitle(if (isRadio) "${artist.name} Radio" else artist.name)
                .setDisplayTitle(if (isRadio) "${artist.name} Radio" else artist.name)
                .setSubtitle(if (isRadio) "Instant station" else "${artist.albumCount} albums")
                .setIsBrowsable(!isRadio)
                .setIsPlayable(true)
                .setMediaType(
                    if (isRadio) MediaMetadata.MEDIA_TYPE_RADIO_STATION else MediaMetadata.MEDIA_TYPE_ARTIST,
                )
                .setArtworkUri(artUri)
                .build()
            return MediaItem.Builder()
                .setMediaId(mediaId)
                .setMediaMetadata(metadata)
                .build()
        }

        val trackId = AutoBrowseTree.extractTrackId(mediaId)
        val track = runCatching { core.getTrack(trackId) }.getOrNull() ?: return null
        val isCached = track.id in PlaybackSessionStore.playableOfflineIds(core, listOf(track.id))
        if (offlineOnly && !isCached) return null

        return AutoBrowseTree.mapTrack(
            track = track,
            artAuthority = artAuthority,
            isOfflineCached = isCached,
            offlineOnly = offlineOnly,
            mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
            isArtCached = AutoBrowseTree.isArtLocallyCached(core, track.coverArtId),
        )
    }

    /**
     * Resolves a single-item or multi-item `onSetMediaItems` request, supporting:
     * - Google Assistant voice search (`requestMetadata.searchQuery`)
     * - Generic *"Hey Google, play music"* (blank `mediaId` + blank `searchQuery`)
     * - Contextual sibling queue expansion (`ctx:<parentId>|track:<trackId>`) preserving tapped index
     * - Playable containers (`playlist:*`, `album:*`, `artist:*`, `radio:artist:*`, `lib:offline`, `for_you:triage`)
     * - Bare track IDs (`track:<id>` or `<id>`)
     */
    suspend fun resolveSetMediaItems(
        core: CoreClient,
        requestedItems: List<MediaItem>,
        startIndex: Int,
        startPositionMs: Long,
        artAuthority: String,
        offlineScope: Boolean = false,
        context: Context? = null,
    ): HydratedQueueResult {
        if (requestedItems.isEmpty()) {
            return HydratedQueueResult(emptyList(), 0, C.TIME_UNSET)
        }

        if (requestedItems.size == 1) {
            val single = requestedItems[0]
            val offlineOnly = offlineScope || AutoBrowseTree.isOfflineId(single.mediaId) || core.isOfflineOnly()
            val mediaId = AutoBrowseTree.unscopedId(single.mediaId)
            if (voiceQuery(single) != null) {
                var shuffle: Boolean? = null
                val items = hydrateMediaItems(core, requestedItems, artAuthority, offlineScope) { target ->
                    if (target == AutoBrowseTree.PLAYLIST_STARRED) shuffle = false
                }
                return HydratedQueueResult(items, 0, C.TIME_UNSET, shuffleEnabled = shuffle)
            }

            val action = StarredAction.entries.firstOrNull { it.id == mediaId }
            if (action != null || mediaId == AutoBrowseTree.PLAYLIST_STARRED) {
                val tracks = expandContainerToTracks(
                    core,
                    AutoBrowseTree.PLAYLIST_STARRED,
                    context?.getString(R.string.auto_browse_starred_favorites),
                    artAuthority,
                    offlineOnly,
                )
                val shuffle = action == StarredAction.SHUFFLE
                val start = if (shuffle && tracks.isNotEmpty()) tracks.indices.random() else 0
                return HydratedQueueResult(tracks, start, C.TIME_UNSET, shuffleEnabled = shuffle)
            }

            if (mediaId.isBlank()) {
                return resolveGenericPlayMusic(core, artAuthority, offlineOnly)
            }

            if (mediaId.startsWith(AutoBrowseTree.PREFIX_RESUME)) {
                val expected = mediaId.removePrefix(AutoBrowseTree.PREFIX_RESUME)
                val restored = restoreQueue(core, artAuthority, offlineOnly)
                return restored?.takeIf { it.items.getOrNull(it.startIndex)?.mediaId == expected }
                    ?: HydratedQueueResult(emptyList(), 0, C.TIME_UNSET)
            }

            val contextual = AutoBrowseTree.parseContextualTrackId(mediaId)
            if (contextual != null) {
                val containerItems = expandContainerToTracks(
                    core = core,
                    containerId = contextual.parentId,
                    fallbackLabel = single.mediaMetadata.extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL),
                    artAuthority = artAuthority,
                    offlineOnly = offlineOnly,
                    preserveExactPositions = contextual.position != null,
                )
                val tappedIdx = contextual.position
                    ?: containerItems.indexOfFirst { it.mediaId == contextual.trackId }
                if (containerItems.getOrNull(tappedIdx)?.mediaId == contextual.trackId) {
                    val safePos = if (startPositionMs == C.TIME_UNSET) C.TIME_UNSET else startPositionMs.coerceAtLeast(0L)
                    return HydratedQueueResult(containerItems, tappedIdx, safePos)
                }
                // A stale playlist position must never select a different occurrence.
                if (contextual.position != null || offlineOnly) {
                    return HydratedQueueResult(emptyList(), 0, C.TIME_UNSET)
                }
            }
        }

        val hydrated = hydrateMediaItems(core, requestedItems, artAuthority, offlineScope, startIndex.coerceAtLeast(0))
        val safeIndex = when {
            hydrated.isEmpty() -> 0
            requestedItems.size == 1 && hydrated.size > 1 -> 0
            startIndex == C.INDEX_UNSET -> 0
            hydrated.size < requestedItems.size -> {
                // Downloads can disappear and Connect can reference a removed song.
                // Keep the offset on the requested occurrence or reject the replacement.
                val requested = startIndex.coerceIn(0, requestedItems.lastIndex)
                val target = AutoBrowseTree.extractTrackId(requestedItems[requested].mediaId)
                val previous = requestedItems.take(requested).count {
                    AutoBrowseTree.extractTrackId(it.mediaId) == target
                }
                hydrated.indices.asSequence().filter { hydrated[it].mediaId == target }
                    .drop(previous).firstOrNull()
                    ?: return HydratedQueueResult(emptyList(), 0, C.TIME_UNSET)
            }
            else -> startIndex.coerceIn(0, hydrated.lastIndex)
        }
        val safePos = if (startPositionMs == C.TIME_UNSET) {
            C.TIME_UNSET
        } else {
            startPositionMs.coerceAtLeast(0L)
        }
        return HydratedQueueResult(hydrated, safeIndex, safePos)
    }

    private data class HydratedTrackSpec(
        val track: FfiTrack,
        val sourceLabel: String?,
        val isAlbumContext: Boolean,
        val isEndless: Boolean = false,
        val reasonLabel: String? = null,
        val isNewPick: Boolean = false,
    )

    /** Prefer structured Assistant fields over a potentially ambiguous transcription. */
    @Suppress("DEPRECATION")
    internal fun voiceQuery(item: MediaItem): String? {
        val request = item.requestMetadata
        val text = request.searchQuery?.trim()?.takeIf { it.isNotEmpty() }
        if (text == null && item.mediaId.isNotBlank()) return null
        val extras = request.extras ?: return text
        if (text != null && (text.endsWith(" radio", ignoreCase = true) ||
                text.contains("radio for ", ignoreCase = true) || text.contains("radio by ", ignoreCase = true))
        ) return text
        fun field(key: String) = extras.getString(key)?.trim()?.takeIf { it.isNotEmpty() }
        val title = field(MediaStore.EXTRA_MEDIA_TITLE)
        val artist = field(MediaStore.EXTRA_MEDIA_ARTIST)
        val album = field(MediaStore.EXTRA_MEDIA_ALBUM)
        val playlist = field(MediaStore.EXTRA_MEDIA_PLAYLIST)
        return when (field(MediaStore.EXTRA_MEDIA_FOCUS)) {
            MediaStore.Audio.Artists.ENTRY_CONTENT_TYPE -> artist?.let { "artist $it" }
            MediaStore.Audio.Albums.ENTRY_CONTENT_TYPE -> album?.let { "album $it" }
            MediaStore.Audio.Playlists.ENTRY_CONTENT_TYPE -> playlist?.let { "playlist $it" }
            else -> when {
                title != null && artist != null -> "song $title by $artist"
                title != null -> "song $title"
                playlist != null -> "playlist $playlist"
                album != null -> "album $album"
                else -> artist?.let { "artist $it" }
            }
        } ?: text
    }

    suspend fun hydrateMediaItems(
        core: CoreClient,
        requestedItems: List<MediaItem>,
        artAuthority: String,
        offlineScope: Boolean = false,
        startIndex: Int? = null,
        onVoiceTarget: (String) -> Unit = {},
    ): List<MediaItem> {
        val offlineOnly = offlineScope || core.isOfflineOnly() ||
            requestedItems.any { AutoBrowseTree.isOfflineId(it.mediaId) }
        var cachedDiscoveryTracks: List<FfiDiscoveryTrack>? = null

        // The phone submits a queue as individual media items. Resolve their metadata
        // in one core call and replay the request to retain order, repeats and extras.
        val directTracks = if (requestedItems.size > 1) {
            val ids = requestedItems.map { item ->
                val id = AutoBrowseTree.unscopedId(item.mediaId)
                if (id.isBlank() || voiceQuery(item) != null || isTrackContainerId(id) ||
                    id.startsWith(AutoBrowseTree.PREFIX_RADIO_ARTIST) ||
                    id.startsWith(AutoBrowseTree.PREFIX_ARTIST)
                ) null else AutoBrowseTree.extractTrackId(id)
            }
            val known = loadTracksById(core, ids.filterNotNull())
            // What plays next comes first, and a song that is here does not wait long for the others.
            val inOrder = (ids.drop(startIndex ?: 0) + ids.take(startIndex ?: 0)).filterNotNull()
            val limitMs = if (startIndex != null && inOrder.firstOrNull() in known) SHORT_FETCH_LIMIT_MS else FETCH_LIMIT_MS
            if (offlineOnly) known else known + fetchMissing(core, inOrder - known.keys, limitMs)
        } else null

        val resolvedTracks = mutableListOf<HydratedTrackSpec>()

        for (item in requestedItems) {
            val searchQuery = voiceQuery(item)
            var mediaId = AutoBrowseTree.unscopedId(item.mediaId)
            if (searchQuery != null) {
                val match = runCatching { core.voiceSearchWithOffline(searchQuery, offlineOnly) }
                    .getOrNull() ?: continue
                onVoiceTarget(match.targetId)
                if (!match.targetId.startsWith(AutoBrowseTree.PREFIX_RADIO_ARTIST)) {
                    appendTracksByIds(
                        core = core,
                        trackIds = match.trackIds,
                        sourceLabel = match.label,
                        isAlbumContext = match.kind == FfiVoiceMatchKind.ALBUM,
                        isNewPick = match.targetId == AutoBrowseTree.FOR_YOU_TRIAGE,
                        out = resolvedTracks,
                    )
                    continue
                }
                // A spoken station and a station tile must use the same artist seed.
                mediaId = match.targetId
            }

            when {
                mediaId.isBlank() -> {
                    val fallback = resolveGenericPlayMusic(core, artAuthority, offlineOnly)
                    val ids = fallback.items.map { AutoBrowseTree.extractTrackId(it.mediaId) }
                    val label = fallback.items.firstOrNull()?.mediaMetadata?.extras
                        ?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL)
                    appendTracksByIds(
                        core = core,
                        trackIds = ids,
                        sourceLabel = label,
                        isAlbumContext = false,
                        out = resolvedTracks,
                    )
                }

                isTrackContainerId(mediaId) -> {
                    val childNodes = runCatching { core.autoChildrenWithOffline(mediaId, offlineOnly) }.getOrDefault(emptyList())
                    val ids = childNodes
                        .filter { it.kind == FfiAutoNodeKind.TRACK }
                        .map { AutoBrowseTree.extractTrackId(it.id) }
                    val label = resolveContainerSourceLabel(core, mediaId, item.mediaMetadata.title?.toString())
                    appendTracksByIds(
                        core = core,
                        trackIds = ids,
                        sourceLabel = label,
                        isAlbumContext = mediaId.startsWith(AutoBrowseTree.PREFIX_ALBUM),
                        isNewPick = mediaId == AutoBrowseTree.FOR_YOU_TRIAGE,
                        out = resolvedTracks,
                    )
                }

                mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_ARTIST) -> {
                    if (offlineOnly) continue
                    val artistId = mediaId.removePrefix(AutoBrowseTree.PREFIX_RADIO_ARTIST)
                    val artistName = runCatching { core.getArtist(artistId) }.getOrNull()?.name
                    val label = resolveContainerSourceLabel(core, mediaId, item.mediaMetadata.title?.toString())
                    val radioTracks = if (!artistName.isNullOrBlank()) {
                        runCatching {
                            core.startRadio(seedSongId = null, seedArtist = artistName, limit = 20u)
                        }.getOrDefault(emptyList())
                    } else {
                        emptyList()
                    }
                    if (radioTracks.isNotEmpty()) {
                        val localById = runCatching {
                            core.getTracksByIds(radioTracks.map { it.songId })
                        }.getOrDefault(emptyList()).associateBy { it.id }
                        for (rt in radioTracks) {
                            val track = localById[rt.songId] ?: AutoBrowseTree.endlessTrackToFfiTrack(rt)
                            resolvedTracks.add(
                                HydratedTrackSpec(
                                    track = track,
                                    sourceLabel = label,
                                    isAlbumContext = false,
                                    isEndless = false,
                                    reasonLabel = rt.reasonLabel.takeIf { it.isNotBlank() },
                                ),
                            )
                        }
                    } else {
                        val ids = collectArtistTrackIds(core, artistId)
                        appendTracksByIds(
                            core = core,
                            trackIds = ids,
                            sourceLabel = label,
                            isAlbumContext = false,
                            out = resolvedTracks,
                        )
                    }
                }

                mediaId.startsWith(AutoBrowseTree.PREFIX_ARTIST) -> {
                    val artistId = mediaId.removePrefix(AutoBrowseTree.PREFIX_ARTIST)
                    val ids = collectArtistTrackIds(core, artistId, offlineOnly)
                    val label = resolveContainerSourceLabel(core, mediaId, item.mediaMetadata.title?.toString())
                    appendTracksByIds(
                        core = core,
                        trackIds = ids,
                        sourceLabel = label,
                        isAlbumContext = false,
                        out = resolvedTracks,
                    )
                }

                else -> {
                    val trackId = AutoBrowseTree.extractTrackId(mediaId)
                    val track = if (directTracks != null) directTracks[trackId]
                        else runCatching { core.getTrack(trackId) }.getOrNull()
                            ?: if (offlineOnly) null else fetchMissing(core, listOf(trackId))[trackId]
                    if (track != null) {
                        val extras = item.mediaMetadata.extras
                        val requestedSeasonal =
                            extras?.getBoolean(AutoBrowseTree.EXTRA_IS_SEASONAL, false) ?: false
                        val requestedDiscovery = requestedSeasonal ||
                            extras?.getBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, false) ?: false
                        val effectiveDiscovery = if (requestedDiscovery && !track.isDiscovery && !track.starred) {
                            val triageRows = cachedDiscoveryTracks ?: runCatching {
                                core.listDiscoveryTriage(pendingOnly = false)
                            }.getOrDefault(emptyList()).also { cachedDiscoveryTracks = it }
                            resolvePendingDiscovery(
                                requestedPendingDiscovery = true,
                                freshTrack = track,
                                discoveryTracks = triageRows,
                            )
                        } else {
                            track.isDiscovery
                        }
                        val effectiveTrack = if (effectiveDiscovery != track.isDiscovery) {
                            track.copy(isDiscovery = effectiveDiscovery, isSeasonal = requestedSeasonal)
                        } else {
                            track
                        }
                        val label = extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL)
                        val isAlbumCtx = AutoBrowseTree.isAlbumContextFromExtras(extras)
                        val isEndless = AutoBrowseTree.isEndlessFromExtras(extras)
                        val reasonLabel = AutoBrowseTree.reasonLabelFromExtras(extras)
                        resolvedTracks.add(
                            HydratedTrackSpec(
                                track = effectiveTrack,
                                sourceLabel = label,
                                isAlbumContext = isAlbumCtx,
                                isEndless = isEndless,
                                reasonLabel = reasonLabel,
                                isNewPick = AutoBrowseTree.isNewPick(item),
                            ),
                        )
                    }
                }
            }
        }

        val offlineIds = PlaybackSessionStore.playableOfflineIds(core, resolvedTracks.map { it.track.id })
        val cachedArt = HashMap<String?, Boolean>()
        return resolvedTracks.mapNotNull { spec ->
            if (offlineOnly && spec.track.id !in offlineIds) return@mapNotNull null
            AutoBrowseTree.mapTrack(
                track = spec.track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(spec.track.id),
                offlineOnly = offlineOnly,
                mediaUri = SoulbeetDataSourceFactory.trackUri(spec.track.id),
                sourceLabel = spec.sourceLabel,
                isArtCached = cachedArt.getOrPut(spec.track.coverArtId) {
                    AutoBrowseTree.isArtLocallyCached(core, spec.track.coverArtId)
                },
                isAlbumContext = spec.isAlbumContext,
                isEndless = spec.isEndless,
                reasonLabel = spec.reasonLabel,
                isNewPick = spec.isNewPick,
            )
        }
    }

    /**
     * Resolves the effective pending-discovery state for [freshTrack] given an existing or
     * requested [requestedPendingDiscovery] flag (for example from a Contextual Mix `!mt.owned`
     * item or a Connect `TransferPlayback` payload before local `discovery_tracks` synced, or
     * under `ReportRealPath=false`).
     *
     * Rules:
     * - If SQLite marks `freshTrack.isDiscovery == true`, returns `true`, but never for a song of
     *   a seasonal mix, which leaves with its season.
     * - If `requestedPendingDiscovery == false` or `freshTrack.starred == true`, returns `false`.
     * - Otherwise preserves `requestedPendingDiscovery == true` unless SQLite `discovery_tracks`
     *   explicitly records a resolved status (`promoted` or `removed`) for `freshTrack.id` with no
     *   active `pending` row.
     */
    internal fun resolvePendingDiscovery(
        requestedPendingDiscovery: Boolean,
        freshTrack: FfiTrack,
        discoveryTracks: List<FfiDiscoveryTrack> = emptyList(),
    ): Boolean {
        if (freshTrack.isDiscovery) return freshTrack.waitsForDecision
        if (!requestedPendingDiscovery) return false
        return isStillStaged(freshTrack, discoveryTracks)
    }

    /**
     * Builds the refreshed [TrackActionContext] after loading [freshTrack] from SQLite, preserving
     * [baseContext.isPendingDiscovery] and [baseContext.isSeasonal] whenever the track has not been
     * starred or explicitly resolved (`promoted`/`removed`) in `discovery_tracks`.
     */
    internal suspend fun refreshTrackActionContext(
        core: CoreClient,
        baseContext: TrackActionContext,
        freshTrack: FfiTrack,
    ): TrackActionContext {
        val wasStaged = baseContext.isPendingDiscovery || baseContext.isSeasonal
        val discoveryTracks = if (freshTrack.isDiscovery || (wasStaged && !freshTrack.starred)) {
            runCatching { core.listDiscoveryTriage(pendingOnly = false) }.getOrDefault(emptyList())
        } else {
            emptyList()
        }
        val isStaged = freshTrack.isDiscovery || resolvePendingDiscovery(
            requestedPendingDiscovery = wasStaged,
            freshTrack = freshTrack,
            discoveryTracks = discoveryTracks,
        )
        val isSeasonal = isStaged && if (freshTrack.isDiscovery) freshTrack.isSeasonal else baseContext.isSeasonal
        val pendingDiscoveryId = if (isStaged) {
            baseContext.discoveryTrackId ?: discoveryTracks.firstOrNull {
                it.songId == freshTrack.id && it.status.trim().equals("pending", ignoreCase = true)
            }?.id
        } else {
            null
        }
        return TrackActionContext(
            trackId = freshTrack.id,
            isPendingDiscovery = isStaged && !isSeasonal,
            isStarred = freshTrack.starred,
            userRating = freshTrack.userRating.toInt(),
            discoveryTrackId = pendingDiscoveryId,
            isSeasonal = isSeasonal,
        )
    }

    suspend fun executeVoiceSearch(
        core: CoreClient,
        query: String,
        artAuthority: String,
        offlineOnly: Boolean = core.isOfflineOnly(),
    ): List<MediaItem> {
        if (query.isBlank()) return emptyList()
        val request = MediaItem.Builder()
            .setRequestMetadata(MediaItem.RequestMetadata.Builder().setSearchQuery(query).build())
            .build()
        val scoped = offlineOnly || core.isOfflineOnly()
        return hydrateMediaItems(core, listOf(request), artAuthority, offlineScope = scoped)
            .map { AutoBrowseTree.scopedItem(it, scoped) }
    }

    suspend fun collectArtistTrackIds(
        core: CoreClient,
        artistId: String,
        offlineOnly: Boolean = core.isOfflineOnly(),
    ): List<String> {
        val albumNodes = runCatching {
            core.autoChildrenWithOffline("${AutoBrowseTree.PREFIX_ARTIST}$artistId", offlineOnly)
        }.getOrDefault(emptyList())

        val trackIds = ArrayList<String>()
        for (albumNode in albumNodes) {
            if (trackIds.size >= MAX_RADIO_QUEUE_SIZE) break
            val childTracks = runCatching { core.autoChildrenWithOffline(albumNode.id, offlineOnly) }.getOrDefault(emptyList())
            for (node in childTracks) {
                if (node.kind == FfiAutoNodeKind.TRACK) {
                    trackIds.add(AutoBrowseTree.extractTrackId(node.id))
                    if (trackIds.size >= MAX_RADIO_QUEUE_SIZE) break
                }
            }
        }
        return trackIds
    }

    suspend fun resolveContainerSourceLabel(
        core: CoreClient,
        containerId: String,
        providedTitle: String?,
    ): String? {
        providedTitle?.trim()?.takeIf { it.isNotEmpty() }?.let { return it }
        return when {
            containerId == AutoBrowseTree.FOR_YOU_DRIVE_MIX -> "Drive Mix"
            containerId == AutoBrowseTree.PLAYLIST_STARRED -> "Favorites"
            containerId == AutoBrowseTree.LIB_OFFLINE -> "Downloads"
            containerId == AutoBrowseTree.FOR_YOU_TRIAGE -> "New Picks"
            containerId == AutoBrowseTree.RADIO_SHUFFLE -> "Library Shuffle"
            containerId.startsWith(AutoBrowseTree.PREFIX_RADIO_MOOD) ->
                runCatching { core.autoChildrenWithOffline(AutoBrowseTree.TAB_RADIO, core.isOfflineOnly()) }
                    .getOrDefault(emptyList())
                    .firstOrNull { it.id == containerId }
                    ?.title
            containerId.startsWith(AutoBrowseTree.PREFIX_RADIO_GENRE) -> {
                val genre = containerId.removePrefix(AutoBrowseTree.PREFIX_RADIO_GENRE)
                if (genre.isNotBlank()) "$genre Radio" else "Genre Radio"
            }
            containerId.startsWith(AutoBrowseTree.PREFIX_PLAYLIST) -> {
                val plId = containerId.removePrefix(AutoBrowseTree.PREFIX_PLAYLIST)
                runCatching { core.listPlaylists() }.getOrDefault(emptyList())
                    .firstOrNull { it.id == plId }
                    ?.name
            }
            containerId.startsWith(AutoBrowseTree.PREFIX_ALBUM) -> {
                val alId = containerId.removePrefix(AutoBrowseTree.PREFIX_ALBUM)
                runCatching { core.getAlbum(alId) }.getOrNull()?.name
            }
            containerId.startsWith(AutoBrowseTree.PREFIX_RADIO_ARTIST) -> {
                val arId = containerId.removePrefix(AutoBrowseTree.PREFIX_RADIO_ARTIST)
                runCatching { core.getArtist(arId) }.getOrNull()?.let { "${it.name} Radio" }
            }
            containerId.startsWith(AutoBrowseTree.PREFIX_ARTIST) -> {
                val arId = containerId.removePrefix(AutoBrowseTree.PREFIX_ARTIST)
                runCatching { core.getArtist(arId) }.getOrNull()?.name
            }
            else -> null
        }
    }

    private suspend fun expandContainerToTracks(
        core: CoreClient,
        containerId: String,
        fallbackLabel: String?,
        artAuthority: String,
        offlineOnly: Boolean,
        preserveExactPositions: Boolean = false,
    ): List<MediaItem> {
        val childNodes = runCatching { core.autoChildrenWithOffline(containerId, offlineOnly) }.getOrDefault(emptyList())
        val trackIds = childNodes
            .filter { it.kind == FfiAutoNodeKind.TRACK }
            .map { AutoBrowseTree.extractTrackId(it.id) }
        if (trackIds.isEmpty()) return emptyList()

        val sourceLabel = resolveContainerSourceLabel(core, containerId, fallbackLabel)
        val offlineIds = PlaybackSessionStore.playableOfflineIds(core, trackIds)
        val tracksById = runCatching { core.getTracksByIds(trackIds.distinct()) }
            .getOrDefault(emptyList())
            .associateBy { it.id }

        // A missing row or evicted file between browsing and hydration invalidates
        // ordered playlist positions. Do not silently shift the selected occurrence.
        if (preserveExactPositions && trackIds.any { it !in tracksById || (offlineOnly && it !in offlineIds) }) {
            return emptyList()
        }
        val isAlbumContainer = containerId.startsWith(AutoBrowseTree.PREFIX_ALBUM)
        val artPaths = childNodes.associate { it.coverArtId to it.coverArtLocalPath }
        val cachedArt = HashMap<String?, Boolean>()
        return trackIds.mapNotNull { id ->
            val track = tracksById[id] ?: return@mapNotNull null
            if (offlineOnly && id !in offlineIds) return@mapNotNull null
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                offlineOnly = offlineOnly,
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabel,
                isArtCached = cachedArt.getOrPut(track.coverArtId) {
                    if (track.coverArtId in artPaths) {
                        artPaths[track.coverArtId]?.let { !NavidromePlaceholderDetector.isPlaceholder(File(it)) } == true
                    } else {
                        AutoBrowseTree.isArtLocallyCached(core, track.coverArtId)
                    }
                },
                isAlbumContext = isAlbumContainer,
                isNewPick = containerId == AutoBrowseTree.FOR_YOU_TRIAGE,
            )
        }
    }

    private suspend fun restoreQueue(
        core: CoreClient,
        artAuthority: String,
        offlineOnly: Boolean,
    ): HydratedQueueResult? {
        val restored = PlaybackSessionStore.restoreSession(core, artAuthority, offlineOnly = offlineOnly)
            ?: return null
        return HydratedQueueResult(
            items = restored.items,
            startIndex = restored.startIndex,
            startPositionMs = restored.startPositionMs,
            shuffleOrder = restored.shuffleOrder,
            isResumption = true,
            continuation = restored.continuation,
        )
    }

    private suspend fun resolveGenericPlayMusic(
        core: CoreClient,
        artAuthority: String,
        offlineOnly: Boolean,
    ): HydratedQueueResult {
        restoreQueue(core, artAuthority, offlineOnly)?.let { return it }

        // Fall back to first playable For You mix/playlist
        val forYouNodes = runCatching { core.autoChildrenWithOffline(AutoBrowseTree.TAB_FOR_YOU, offlineOnly) }
            .getOrDefault(emptyList())
        for (node in forYouNodes) {
            val tracks = expandContainerToTracks(core, node.id, node.title, artAuthority, offlineOnly)
            if (tracks.isNotEmpty()) {
                return HydratedQueueResult(tracks, 0, C.TIME_UNSET)
            }
        }

        // Fall back to offline downloaded tracks
        val offlineTracks = expandContainerToTracks(
            core = core,
            containerId = AutoBrowseTree.LIB_OFFLINE,
            fallbackLabel = "Downloads",
            artAuthority = artAuthority,
            offlineOnly = true,
        )
        return HydratedQueueResult(offlineTracks, 0, C.TIME_UNSET)
    }

    private fun isTrackContainerId(mediaId: String): Boolean =
        mediaId.startsWith(AutoBrowseTree.PREFIX_PLAYLIST) ||
            mediaId.startsWith(AutoBrowseTree.PREFIX_ALBUM) ||
            mediaId == AutoBrowseTree.LIB_OFFLINE ||
            mediaId == AutoBrowseTree.FOR_YOU_DRIVE_MIX ||
            mediaId == AutoBrowseTree.FOR_YOU_TRIAGE ||
            mediaId == AutoBrowseTree.RADIO_SHUFFLE ||
            mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_MOOD) ||
            mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_GENRE)

    private suspend fun loadTracksById(core: CoreClient, ids: List<String>): Map<String, FfiTrack> {
        if (ids.isEmpty()) return emptyMap()
        return runCatching { core.getTracksByIds(ids.distinct()) }
            .getOrDefault(emptyList())
            .associateBy { it.id }
    }

    /**
     * A list from the server can name songs that came after the last sync of this phone. Without this
     * they would be left out, and a tap on one would do nothing. The music waits only [limitMs].
     */
    private suspend fun fetchMissing(
        core: CoreClient,
        ids: Collection<String>,
        limitMs: Long = FETCH_LIMIT_MS,
    ): Map<String, FfiTrack> {
        val missing = ids.filter { it.isNotBlank() }.distinct().take(MAX_FETCHED_SONGS)
        if (missing.isEmpty()) return emptyMap()
        val found = java.util.concurrent.ConcurrentHashMap<String, FfiTrack>()
        withTimeoutOrNull(limitMs) {
            for (some in missing.chunked(FETCHED_AT_ONCE)) {
                some.map { id ->
                    async { runCatching { core.syncSongById(id) }.getOrNull()?.let { found[id] = it } }
                }.awaitAll()
            }
        }
        return found
    }

    private const val FETCH_LIMIT_MS = 5_000L
    private const val SHORT_FETCH_LIMIT_MS = 500L
    private const val MAX_FETCHED_SONGS = 24
    private const val FETCHED_AT_ONCE = 4

    private suspend fun appendTracksByIds(
        core: CoreClient,
        trackIds: List<String>,
        sourceLabel: String?,
        isAlbumContext: Boolean,
        out: MutableList<HydratedTrackSpec>,
        isNewPick: Boolean = false,
    ) {
        val byId = loadTracksById(core, trackIds)
        for (id in trackIds) {
            val track = byId[id] ?: continue
            out.add(HydratedTrackSpec(track, sourceLabel, isAlbumContext, isNewPick = isNewPick))
        }
    }
}

/**
 * Unified Media3 [MediaLibraryService] powering both Android Auto (4-tab `CAR.VALIDATOR` browse
 * tree, 2-slot context-aware custom actions, voice search, car-ignition resumption) and the
 * Jetpack Compose mobile client through a single [ExoPlayer] + [CoreClient] instance.
 */
@OptIn(UnstableApi::class)
class SoulbeetMediaLibraryService : MediaLibraryService() {

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val repository: SoulbeetMediaRepository = SoulbeetMediaRepository.shared
    private val scrobbleTracker = ScrobbleTracker(
        history = { runCatching { coreOrNull()?.discoveryHistorySync() }.getOrNull() },
    )
    private var continuation: PlaybackContinuation? = null
    private val searchResultCache = BoundedSearchCache()
    private val offlineBrowsers = java.util.concurrent.ConcurrentHashMap.newKeySet<MediaSession.ControllerInfo>()
    private val copiesBeingReplaced = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()
    private val replayGainAudioProcessor = ReplayGainAudioProcessor()

    private var player: Player? = null
    private lateinit var local: ExoPlayer
    private lateinit var localTransport: SessionTransportPlayer
    private lateinit var sessionPlayer: SessionTransportPlayer
    private var dataSourceFactory: SoulbeetDataSourceFactory? = null
    private var mediaLibrarySession: MediaLibrarySession? = null
    private var progressPollingJob: Job? = null
    private var trackRefreshJob: Job? = null
    private var transientRetryJob: Job? = null
    private var retryCause = PlaybackFailure.LOAD
    private val automaticAttempts = AutomaticAttempts()
    private var streamBaseOffsetMs: Long = 0L
    private var isReloadingForTimeOffset: Boolean = false
    private var currentTrackContext: TrackActionContext? = null
    private var currentTrackReplayGain: ReplayGainMetadata? = null
    private var currentTrackIsAlbumContext: Boolean = false
    private var trackContextGeneration: Long = 0L
    private var trackButtons = TrackActionBindings(null, LibrarySecondaryAction.START_RADIO, 0L)
    private val activePrefetchParents = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()
    private val lastNotifyChangedByParentMs = java.util.concurrent.ConcurrentHashMap<String, Long>()
    private val autoMixesRefreshCoordinator: AutoMixesRefreshCoordinator by lazy {
        AutoMixesRefreshCoordinator(
            isOnline = { isDeviceOnline() },
            onNotifyChildrenChanged = { parentId, itemCount ->
                withContext(Dispatchers.Main.immediate) {
                    mediaLibrarySession?.notifyChildrenChanged(parentId, itemCount, null)
                }
            },
        )
    }

    // Headless Endless session tracking & refill state (accessed on Main except AtomicLong).
    private val recentPlayedIds: ArrayDeque<String> = ArrayDeque()
    private val recentSkippedIds: ArrayDeque<String> = ArrayDeque()
    private val sessionHistoryIds: LinkedHashSet<String> = LinkedHashSet()
    private val queueGeneration = AtomicLong(0L)
    private val transportIntent = TransportIntent()
    private val queueCommandMutex = Mutex()

    /** What Undo can still bring back, by key. Emptied when another queue takes over. */
    private val queueCuts = OpenQueueCuts()
    private var isCuttingQueue = false
    private val behindPicks = QueueBehindPicks(queueCuts::endlessEdition) { waits ->
        repository.updateQueueWaits(waits)
        sessionPlayer.publishCommands()
    }

    /** Another device is controlled, or a newer queue is on its way. */
    private var behindPicksHasToWait = false
    private var endlessJob: Job? = null
    private var endlessEnabled: Boolean = true
    private var endlessFeel: FfiEndlessFeel = FfiEndlessFeel.BALANCED
    private var endlessBatchSize: Int = DEFAULT_ENDLESS_BATCH_SIZE
    private var endlessTriggerRemaining: Int = DEFAULT_ENDLESS_TRIGGER_REMAINING
    private var endlessIncludeDiscovery: Boolean = false
    private var endlessSettingsLoaded: Boolean = false
    private var pendingAutoResumeOnEndlessAppend: Boolean = false
    private var isMutatingEndlessTail: Boolean = false
    private var isApplyingCustomShuffleOrder: Boolean = false
    private var lastShuffleOrder: IntArray? = null
    private var pendingPinnedShuffleStart: PendingPinnedShuffle? = null
    private var pendingRestoredShuffle: RestoredShuffle? = null
    private var enablingRestoredShuffle = false
    private var hadLiveQueue = false
    private var playlistEdited = false
    private val pendingResumptions = MutableStateFlow(0)
    private var installingPhoneQueue = false
    private var untouchedPhoneQueue: SessionSnapshot? = null
    @Volatile private var restoredStreamPositionMs: Long? = null
    private var consecutiveEndlessFailures: Int = 0
    private var lastEndlessFailureMs: Long = 0L
    private var lastActiveTrackId: String? = null
    private var lastActiveTrackDurationMs: Long = 0L
    private var lastActivePositionMs: Long = 0L
    private var pendingTransitionPrevTrackId: String? = null
    private var pendingTransitionPrevPositionMs: Long? = null
    private var pendingTransitionPrevDurationMs: Long? = null
    private var networkQualityMonitor: NetworkQualityMonitor? = null
    private var sleepTimerController: SleepTimerController? = null

    private val artAuthority: String
        get() = CoverArtContentProvider.authorityFor(applicationContext)

    private fun localizedContext(): Context =
        LocalizedContext.wrap(this, LocalizedContext.readSavedLocaleTag(this))

    // Legacy MediaBrowser and MediaController use different callbacks for the same host.
    private fun isOfflineBrowser(controller: MediaSession.ControllerInfo): Boolean =
        controller in offlineBrowsers ||
            (controller.controllerVersion == MediaSession.ControllerInfo.LEGACY_CONTROLLER_VERSION &&
                controller.uid >= 0 && offlineBrowsers.any { browser ->
                    browser.controllerVersion == MediaSession.ControllerInfo.LEGACY_CONTROLLER_VERSION &&
                        browser.uid == controller.uid && browser.packageName == controller.packageName
                })

    private fun coreOrNull(): CoreClient? = SoulbeetCoreProvider.getOrNull()

    private suspend fun awaitCore(): CoreClient? = SoulbeetCoreProvider.awaitOrNull()

    private suspend fun resolveCore(): CoreClient? =
        coreOrNull() ?: withContext(Dispatchers.IO) { awaitCore() }

    override fun onCreate() {
        super.onCreate()
        repository.transferClock = scrobbleTracker::freezeTransfer
        setMediaNotificationProvider(LateCoverNotifications(this, SoulbeetMediaNotificationProvider(this)))

        val monitor = NetworkQualityMonitor(this) { isUnmetered ->
            repository.setIsUnmeteredNetwork(isUnmetered)
        }
        monitor.start()
        networkQualityMonitor = monitor
        repository.setIsUnmeteredNetwork(monitor.isUnmetered.value)

        val dsFactory = SoulbeetDataSourceFactory(
            context = applicationContext,
            coreProvider = { coreOrNull() },
            qualityProfileProvider = {
                val unmetered = networkQualityMonitor?.isUnmetered?.value
                    ?: repository.playbackState.value.isUnmeteredNetwork
                resolveEffectiveAudioQuality(
                    profileKey = repository.playbackState.value.qualityProfileKey,
                    isUnmetered = unmetered,
                )
            },
            onResolvedOfflineState = { trackId, isLocalFile ->
                repository.updateIsOfflineCached(trackId, isLocalFile)
                if (isLocalFile) {
                    serviceScope.launch(Dispatchers.Main.immediate) {
                        seekPromotedLocalFile(trackId)
                    }
                }
            },
            onUnplayableCopy = ::replaceCopy,
        )
        dataSourceFactory = dsFactory

        val extractorsFactory = BufferedOggExtractors(
            DefaultExtractorsFactory().setConstantBitrateSeekingEnabled(true),
        ) { trackId ->
            val resume = restoredStreamPositionMs
            if (resume == null) {
                dsFactory.enableBufferedSeeks(trackId, repository.streamDurationMs(trackId))
            } else {
                // The extractor already knows this Opus response cannot seek. Waiting
                // for the timeline lets Media3 issue another request at byte zero.
                val pin = dsFactory.getPinnedSource(trackId)
                if (pin?.source is FfiPlaybackSource.StreamUrl) {
                    serviceScope.launch {
                        val active = player ?: return@launch
                        if (restoredStreamPositionMs == resume && active.playbackState == Player.STATE_BUFFERING &&
                            dsFactory.getPinnedSource(trackId) === pin
                        ) {
                            seekStreamAt(active, resume, trackId, fromRestore = true)
                        }
                    }
                }
                null
            }
        }

        val loadControl = DefaultLoadControl.Builder()
            .setBackBuffer(BACK_BUFFER_DURATION_MS, /* retainBackBufferFromKeyframe = */ true)
            .build()

        val audioAttributes = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()

        val renderersFactory = object : DefaultRenderersFactory(this) {
            override fun buildAudioSink(
                context: Context,
                enableFloatOutput: Boolean,
                enableAudioTrackPlaybackParams: Boolean,
            ): AudioSink = DefaultAudioSink.Builder(context)
                // Keep DefaultRenderersFactory's `enableFloatOutput` (default false) so 24/32-bit
                // PCM routes through Media3's ToInt16PcmAudioProcessor into `audioProcessorChain`
                // instead of bypassing custom AudioProcessors on Media3 1.5.1.
                .setEnableFloatOutput(enableFloatOutput)
                .setEnableAudioTrackPlaybackParams(enableAudioTrackPlaybackParams)
                .setAudioProcessors(arrayOf(replayGainAudioProcessor))
                .build()
        }

        local = ExoPlayer.Builder(this, renderersFactory)
            .setMediaSourceFactory(
                DefaultMediaSourceFactory(dsFactory, extractorsFactory)
                    .setLoadErrorHandlingPolicy(PlaybackErrorPolicy),
            )
            .setLoadControl(loadControl)
            .setAudioAttributes(audioAttributes, /* handleAudioFocus = */ true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()

        local.addListener(playerListener)
        player = local
        repository.cast = GoogleCast(repository, { player as? OutputPlayer }, ::canCast, ::startCast, ::stopCast)
        serviceScope.launch {
            repository.playbackState.map { it.offlineOnly || it.isRemoteControlling }
                .distinctUntilChanged().collect { if (it) repository.cast?.end() }
        }

        sleepTimerController = SleepTimerController(
            scope = serviceScope,
            // Also while the song loads again: the music would start after the timer ended.
            isPlaying = { player?.playWhenReady == true },
            getVolume = { player?.volume ?: 1.0f },
            setVolume = { vol -> player?.volume = vol },
            pausePlayer = { player?.pause() },
            seekCurrentTrackToStart = {
                val active = player ?: return@SleepTimerController
                val idx = active.currentMediaItemIndex
                if (idx != C.INDEX_UNSET) {
                    active.seekTo(idx, 0L)
                }
            },
            onStateChanged = { timerState ->
                repository.updateSleepTimer(timerState)
            },
        )

        // Cancel local Sleep Timer when phone switches into remote Connect control.
        serviceScope.launch {
            repository.playbackState
                .map { it.isRemoteControlling }
                .distinctUntilChanged()
                .collect { isRemote ->
                    if (isRemote) {
                        sleepTimerController?.cancel()
                    }
                    publishControllerCustomLayouts(
                        currentTrackContext,
                        repository.playbackState.value.librarySecondaryAction,
                    )
                }
        }

        localTransport = transport(local)
        sessionPlayer = localTransport
        serviceScope.launch {
            combine(
                repository.playbackState.map { it.notice }.distinctUntilChanged(),
                repository.localeVersion,
            ) { notice, _ -> notice }.collect { notice ->
                val text = notice?.let { localizedContext().getString(it.label) }
                sessionPlayer.showNotice(text, failed = notice is PlaybackNotice.Failed)
            }
        }
        serviceScope.launch {
            combine(
                repository.playbackState.map { it.isRemoteControlling }.distinctUntilChanged(),
                repository.isQueueComing,
            ) { isRemote, isComing -> isRemote || isComing }
                .distinctUntilChanged()
                .collectLatest { hasToWait ->
                    behindPicksHasToWait = hasToWait
                    sessionPlayer.publishCommands()
                    // Media3 has the request for the newer queue in its own handler message.
                    yield()
                    player?.let(::showQueueBehindPicks)
                }
        }
        val sessionBuilder = MediaLibrarySession.Builder(this, sessionPlayer, libraryCallback)
        val openApp = packageManager.getLaunchIntentForPackage(packageName)?.let { launchIntent ->
            launchIntent.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            PendingIntent.getActivity(
                this,
                0,
                launchIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        }
        openApp?.let(sessionBuilder::setSessionActivity)
        mediaLibrarySession = sessionBuilder.build()
        serviceScope.launch {
            repository.elsewhere.collectLatest { there ->
                showElsewhere(there, openApp)
                // A jump inside the song says nothing by itself.
                while (there?.song?.isPlaying == true) {
                    delay(ELSEWHERE_POSITION_MS)
                    elsewhere?.show(there)
                }
            }
        }

        // A head unit can stay connected while setup finishes on the phone.
        serviceScope.launch {
            SoulbeetCoreProvider.clients.drop(1).collect { client ->
                repository.cast?.end()
                dataSourceFactory?.clearAllPinnedSources()
                if (client != null) {
                    repository.forgetFailure(PlaybackFailure.NO_SERVER)
                    client.setActiveLocale(
                        LocalizedContext.effectiveBcp47(this@SoulbeetMediaLibraryService),
                    )
                }
                searchResultCache.clear()
                val count = if (client == null) 1 else AutoBrowseTree.MAX_ROOT_TABS
                val session = mediaLibrarySession ?: return@collect
                for (controller in session.connectedControllers) {
                    refreshControllerCommands(session, controller)
                }
                session.notifyChildrenChanged(AutoBrowseTree.ROOT_ID, count, null)
                session.notifyChildrenChanged(AutoBrowseTree.offlineId(AutoBrowseTree.ROOT_ID), count, null)
            }
        }

        // What the app decides about the song shows on the lock screen, in the car and in the notification too.
        serviceScope.launch {
            repository.playbackState
                .map { it.toTrackActionContext() }
                .distinctUntilChanged()
                .collect(::followShownSong)
        }

        // A removed song can finish playing, but its old buttons must stop accepting presses.
        serviceScope.launch {
            repository.goneSongIds.drop(1).collect {
                publishControllerCustomLayouts(currentTrackContext, repository.playbackState.value.librarySecondaryAction)
            }
        }

        // Refresh Android Auto & lockscreen custom layouts live when Settings change the secondary library action.
        serviceScope.launch {
            repository.playbackState
                .map { it.librarySecondaryAction to it.offlineOnly }
                .distinctUntilChanged()
                .drop(1)
                .collect { (secondaryAction, _) ->
                    publishControllerCustomLayouts(currentTrackContext, secondaryAction)
                }
        }

        // A heart that changed in the app shows in the notification and the car too, and the next
        // press there turns over the right one.
        serviceScope.launch {
            repository.playbackState
                .map { it.currentTrackId to it.isStarred }
                .distinctUntilChanged()
                .collect { (trackId, starred) ->
                    val context = currentTrackContext?.takeIf { it.trackId == trackId && it.isStarred != starred }
                        ?: return@collect
                    val updated = context.copy(
                        isStarred = starred,
                        isPendingDiscovery = !starred && context.isPendingDiscovery,
                        isSeasonal = !starred && context.isSeasonal,
                    )
                    currentTrackContext = updated
                    refreshActiveMetadata(updated)
                    publishControllerCustomLayouts(updated, repository.playbackState.value.librarySecondaryAction)
                }
        }

        // Apply ReplayGain mode/preamp changes live with smooth 15ms PCM ramping.
        serviceScope.launch {
            repository.playbackState
                .map { it.replayGainMode to it.replayGainPreampDb }
                .distinctUntilChanged()
                .collect {
                    updateReplayGainTarget(player)
                }
        }

        // Load Endless settings on startup / core attach (works headless in Android Auto too).
        serviceScope.launch {
            val initialRepo = repository.playbackState.value
            endlessEnabled = initialRepo.endlessEnabled
            endlessFeel = parseEndlessFeel(initialRepo.endlessFeel)
            endlessBatchSize = initialRepo.endlessBatchSize.coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
            endlessTriggerRemaining = initialRepo.endlessTriggerRemaining.coerceIn(
                MIN_ENDLESS_TRIGGER_REMAINING,
                MAX_ENDLESS_TRIGGER_REMAINING,
            )
            endlessIncludeDiscovery = initialRepo.endlessIncludeDiscovery
            val core = withContext(Dispatchers.IO) { awaitCore() }
            if (core != null) {
                core.setActiveLocale(
                    LocalizedContext.effectiveBcp47(this@SoulbeetMediaLibraryService),
                )
                loadEndlessSettingsFromCore(core)
            }
        }

        // Keep service Endless tuning parameters in sync with Settings UI edits.
        serviceScope.launch {
            repository.playbackState
                .map {
                    FfiEndlessSettings(
                        it.endlessEnabled,
                        parseEndlessFeel(it.endlessFeel),
                        it.endlessBatchSize.toUInt(),
                        it.endlessTriggerRemaining.toUInt(),
                        it.endlessIncludeDiscovery,
                    )
                }
                .distinctUntilChanged()
                .drop(1)
                .collect { settings ->
                    endlessEnabled = settings.enabled
                    endlessFeel = settings.feel
                    endlessBatchSize = settings.batchSize.toInt()
                    endlessTriggerRemaining = settings.triggerRemaining.toInt()
                    endlessIncludeDiscovery = settings.includeDiscovery
                }
        }

        // Refresh Android Auto browse tabs when foreground phone sync updates mixes in SQLite.
        serviceScope.launch {
            repository.mixesSyncVersion
                .drop(1)
                .collect {
                    notifyAutoMixTabsChanged()
                }
        }

        // Refresh custom action labels and browse tree when the app locale changes at runtime.
        serviceScope.launch {
            repository.localeVersion
                .drop(1)
                .collect {
                    publishControllerCustomLayouts(
                        trackContext = currentTrackContext,
                        secondaryAction = repository.playbackState.value.librarySecondaryAction,
                        forceRefresh = true,
                    )
                    searchResultCache.clear()
                    val session = mediaLibrarySession ?: return@collect
                    val count = if (coreOrNull() == null) 1 else AutoBrowseTree.MAX_ROOT_TABS
                    session.notifyChildrenChanged(AutoBrowseTree.ROOT_ID, count, null)
                    session.notifyChildrenChanged(AutoBrowseTree.offlineId(AutoBrowseTree.ROOT_ID), count, null)
                    session.notifyChildrenChanged(AutoBrowseTree.RECENT_ROOT_ID, 1, null)
                }
        }
    }

    private fun maybeRefreshStaleAutoMixes(core: CoreClient, offlineOnly: Boolean = false) {
        if (offlineOnly || core.isOfflineOnly() || !isDeviceOnline()) return
        serviceScope.launch(Dispatchers.IO) {
            autoMixesRefreshCoordinator.maybeRefresh(core = core, offlineOnly = offlineOnly)
        }
    }

    private suspend fun notifyAutoMixTabsChanged() {
        val session = mediaLibrarySession ?: return
        val core = coreOrNull() ?: return
        val offlineOnly = repository.playbackState.value.offlineOnly || core.isOfflineOnly()
        for (tab in listOf(AutoBrowseTree.TAB_FOR_YOU, AutoBrowseTree.TAB_PLAYLISTS)) {
            val offlineTab = AutoBrowseTree.offlineId(tab)
            val notifyOffline = session.getSubscribedControllers(offlineTab).isNotEmpty()
            val counts = try {
                withContext(Dispatchers.IO) {
                    val count = core.autoChildrenWithOffline(tab, offlineOnly).size
                    val local = if (notifyOffline && !offlineOnly) core.autoChildrenWithOffline(tab, true).size else count
                    count to local
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                continue
            }
            if (session !== mediaLibrarySession) return
            session.notifyChildrenChanged(tab, counts.first, null)
            if (notifyOffline) session.notifyChildrenChanged(offlineTab, counts.second, null)
        }
    }

    private fun updateReplayGainTarget(currentPlayer: Player? = player) {
        val state = repository.playbackState.value
        val effectiveAlbumContext = currentTrackIsAlbumContext &&
            (currentPlayer?.shuffleModeEnabled != true)
        val linearGain = ReplayGainCalculator.computeLinearGain(
            rg = currentTrackReplayGain,
            mode = state.replayGainMode,
            preampDb = state.replayGainPreampDb,
            isAlbumContext = effectiveAlbumContext,
            preventClipping = true,
        )
        replayGainAudioProcessor.setTargetGain(linearGain)
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaLibrarySession? =
        mediaLibrarySession

    private var elsewhere: ElsewhereSession? = null

    private fun showElsewhere(there: ElsewherePlayback?, openApp: PendingIntent?) {
        val shown = elsewhere
        if (there != null) {
            shown?.show(there) ?: ElsewhereSession(this, there, openApp).let {
                elsewhere = it
                addSession(it.session)
            }
            return
        }
        if (shown == null) return
        endElsewhere()
        // Shows the paused song of this phone again, or nothing.
        mediaLibrarySession?.let { onUpdateNotification(it, startInForegroundRequired = false) }
    }

    private fun endElsewhere() {
        elsewhere?.let {
            removeSession(it.session)
            it.release()
        }
        elsewhere = null
    }

    /** One player in the notification: the one the listener has in the hand. */
    override fun onUpdateNotification(session: MediaSession, startInForegroundRequired: Boolean) {
        if (session !== (elsewhere?.session ?: mediaLibrarySession)) return
        ifForegroundIsRefused({ super.onUpdateNotification(session, startInForegroundRequired) }) {
            super.onUpdateNotification(session, false)
        }
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        val currentPlayer = player
        val snapshot = captureSessionSnapshot(currentPlayer)
        val core = coreOrNull()
        // The notification goes on to control music that plays on another device.
        val shouldStop = elsewhere?.isPlaying != true &&
            (currentPlayer == null || !currentPlayer.playWhenReady || currentPlayer.mediaItemCount == 0)
        persistSessionDetached(core, snapshot)
        if (!shouldStop) return
        serviceScope.launch {
            try {
                withTimeoutOrNull(TASK_REMOVED_SAVE_TIMEOUT_MS) {
                    PlaybackSessionStore.awaitPendingSave()
                }
            } finally {
                val p = player
                if (p == null || !p.playWhenReady || p.mediaItemCount == 0) {
                    stopSelf()
                }
            }
        }
    }

    override fun onDestroy() {
        repository.cast?.release()
        repository.cast = null
        repository.carConnected.value = false
        repository.transferClock = null
        sleepTimerController?.onDestroy()
        sleepTimerController = null
        networkQualityMonitor?.stop()
        networkQualityMonitor = null
        progressPollingJob?.cancel()
        progressPollingJob = null
        trackRefreshJob?.cancel()
        trackRefreshJob = null
        cancelEndlessJob()
        resetTransientRetryState()

        val currentPlayer = player
        val snapshot = captureSessionSnapshot(currentPlayer)?.copy(isPlaying = false)
        persistSessionDetached(coreOrNull(), snapshot)

        trackButtons.retire()
        endElsewhere()
        // Release MediaLibrarySession BEFORE releasing ExoPlayer per Media3 lifecycle contract.
        mediaLibrarySession?.release()
        mediaLibrarySession = null

        if (currentPlayer != null) {
            currentPlayer.removeListener(playerListener)
            currentPlayer.release()
        }
        player = null
        repository.sequentialTrackId = null
        repository.sourceLost = false
        repository.updateQueueWaits(false)
        clearStreamBaseOffset()
        dataSourceFactory?.clearAllPinnedSources()
        dataSourceFactory = null
        searchResultCache.clear()
        serviceScope.cancel()
        super.onDestroy()
    }

    private val libraryCallback = object : MediaLibrarySession.Callback {

        override fun onConnect(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): MediaSession.ConnectionResult {
            // Kick off a non-blocking, cooldown-guarded contextual mix staleness refresh
            // when a head unit or controller attaches.
            serviceScope.launch(Dispatchers.IO) {
                val core = awaitCore() ?: return@launch
                autoMixesRefreshCoordinator.maybeRefresh(
                    core = core,
                    offlineOnly = repository.playbackState.value.offlineOnly,
                )
            }

            return MediaSession.ConnectionResult.AcceptedResultBuilder(session)
                .setAvailableSessionCommands(controllerCommands(controller))
                .setCustomLayout(trackButtons.layout)
                .build()
        }

        override fun onPostConnect(session: MediaSession, controller: MediaSession.ControllerInfo) {
            if (NotificationCustomLayout.isAndroidAutoController(session, controller)) {
                repository.carConnected.value = true
            }
        }

        override fun onDisconnected(session: MediaSession, controller: MediaSession.ControllerInfo) {
            if (repository.carConnected.value) {
                repository.carConnected.value = session.connectedControllers.any {
                    it != controller && NotificationCustomLayout.isAndroidAutoController(session, it)
                }
            }
            offlineBrowsers.remove(controller)
            sessionPlayer.finishInteraction(controller)
        }

        override fun onPlayerInteractionFinished(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            playerCommands: Player.Commands,
        ) {
            sessionPlayer.finishInteraction(controller)
        }

        override fun onGetLibraryRoot(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<MediaItem>> = serviceScope.future {
            if (params?.isOffline == true) {
                offlineBrowsers.add(browser)
            } else if (params?.isRecent != true) {
                offlineBrowsers.remove(browser)
            }
            val rootExtras = Bundle().apply {
                putBoolean(AutoBrowseTree.EXTRAS_KEY_CONTENT_STYLE_SUPPORTED, true)
                putBoolean(AutoBrowseTree.EXTRAS_KEY_SEARCH_SUPPORTED, AutoLibraryState.supportsSearch())
                putInt(
                    MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM,
                )
                putInt(
                    MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM,
                )
            }
            val isRecent = params?.isRecent == true
            val responseParams = LibraryParams.Builder()
                .setExtras(rootExtras)
                .setOffline(params?.isOffline ?: false)
                .setRecent(isRecent)
                .setSuggested(params?.isSuggested ?: false)
                .build()
            val rootItem = if (isRecent) {
                AutoBrowseTree.recentRootMediaItem(localizedContext())
            } else {
                AutoBrowseTree.rootMediaItem()
            }
            LibraryResult.ofItem(AutoBrowseTree.scopedItem(rootItem, params?.isOffline == true), responseParams)
        }

        override fun onGetChildren(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            parentId: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> =
            serviceScope.future(Dispatchers.IO) {
                val core = awaitCore()
                if (core == null) {
                    val hints = AutoLibraryState.unavailablePage(parentId, page, pageSize)
                    return@future LibraryResult.ofItemList(hints, params)
                }
                val offlineOnly = isOfflineBrowser(browser) || params?.isOffline == true ||
                    AutoBrowseTree.isOfflineId(parentId) || core.isOfflineOnly()
                val pageResult = try {
                    AutoBrowseTree.loadChildrenWithTotal(
                        core = core,
                        parentId = parentId,
                        page = page,
                        pageSize = pageSize,
                        artAuthority = artAuthority,
                        offlineOnly = offlineOnly,
                        packageName = applicationContext.packageName,
                        context = localizedContext(),
                    )
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    return@future LibraryResult.ofError(SessionError.ERROR_IO)
                }

                if (!offlineOnly) {
                    if (parentId == AutoBrowseTree.TAB_FOR_YOU) {
                        maybeRefreshStaleAutoMixes(core = core, offlineOnly = false)
                    }
                    val coverArtIds = pageResult.items.mapNotNull {
                        it.mediaMetadata.extras?.getString(AutoBrowseTree.EXTRA_COVER_ART_ID)
                    }
                    prefetchCoverArtAsync(
                        core = core,
                        coverArtIds = coverArtIds,
                        notifyParentId = parentId,
                        notifyItemCount = pageResult.totalCount,
                        notifyParams = params,
                    )
                }

                LibraryResult.ofItemList(ImmutableList.copyOf(pageResult.items), params)
            }

        override fun onGetItem(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            mediaId: String,
        ): ListenableFuture<LibraryResult<MediaItem>> =
            serviceScope.future(Dispatchers.IO) {
                val localizedCtx = localizedContext()
                val root = when (AutoBrowseTree.unscopedId(mediaId)) {
                    AutoBrowseTree.ROOT_ID -> AutoBrowseTree.rootMediaItem()
                    AutoBrowseTree.RECENT_ROOT_ID -> AutoBrowseTree.recentRootMediaItem(localizedCtx)
                    else -> null
                }
                if (root != null) {
                    return@future LibraryResult.ofItem(root.buildUpon().setMediaId(mediaId).build(), null)
                }
                val core = awaitCore()
                    ?: return@future LibraryResult.ofError(AutoLibraryState.unavailable())
                val resolved = MediaLibraryResolver.resolveItemById(
                    core = core,
                    mediaId = mediaId,
                    artAuthority = artAuthority,
                    packageName = applicationContext.packageName,
                    context = localizedCtx,
                ) ?: return@future LibraryResult.ofError(SessionError.ERROR_BAD_VALUE)
                LibraryResult.ofItem(resolved, null)
            }

        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> =
            serviceScope.future(Dispatchers.Main.immediate) {
                val request = transportIntent.queueReplacementGeneration
                val offline = isOfflineBrowser(controller)
                val items = withContext(Dispatchers.IO) {
                    val core = coreOrNull() ?: awaitCore() ?: return@withContext emptyList<MediaItem>()
                    MediaLibraryResolver.hydrateMediaItems(core, mediaItems, artAuthority, offlineScope = offline)
                }
                if (!transportIntent.isQueueCurrent(request)) throw UnsupportedOperationException("Queue changed")
                items.toMutableList()
            }

        // A stop or clear can arrive while the player is already idle, with no listener event.
        @Suppress("OVERRIDE_DEPRECATION")
        override fun onPlayerCommandRequest(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            playerCommand: Int,
        ): Int {
            when (playerCommand) {
                Player.COMMAND_SET_MEDIA_ITEM -> supersedePlayback(queueReplaced = true)
                Player.COMMAND_STOP -> supersedePlayback()
                Player.COMMAND_CHANGE_MEDIA_ITEMS -> supersedePlayback(songStays = true)
            }
            // The app's own screens tell it at the press.
            val isAppScreen = controller.connectionHints.getBoolean(AutoCustomActions.HINT_APP_SCREENS)
            if (!isAppScreen && choosesMusic(playerCommand)) repository.onMusicChosen?.invoke()
            return SessionResult.RESULT_SUCCESS
        }

        override fun onSetMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
            startIndex: Int,
            startPositionMs: Long,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> =
            serviceScope.future(Dispatchers.Main.immediate) {
                val request = supersedePlayback(queueReplaced = true)
                sessionPlayer.finishInteraction(controller)
                val offline = isOfflineBrowser(controller)
                val preparedPin = pendingPinnedShuffleStart?.takeIf { it.generation == queueGeneration.get() }
                pendingPinnedShuffleStart = null
                val resolved = repository.whileQueueComes {
                    transportIntent.resolveSelection(
                        request = request,
                        clear = mediaItems.isEmpty(),
                        onRejected = { error ->
                            // Media3 can identify a legacy System UI request as the notification controller.
                            if (!mediaSession.isMediaNotificationController(controller)) {
                                sessionPlayer.rejectSelection(controller)
                            }
                            if (error != null) {
                                mediaSession.sendError(controller, error)
                                if (waitsForAttempt) tryAgainSoon()
                            }
                            // Media3 controllers optimistically show the requested queue. Reapplying
                            // the current commands republishes PlayerInfo after the failed request
                            // is acknowledged, without changing the player's position or play state.
                            refreshControllerCommands(mediaSession, controller)
                        },
                    ) {
                        withContext(Dispatchers.IO) {
                            val core = awaitCore() ?: return@withContext null
                            MediaLibraryResolver.resolveSetMediaItems(
                                core = core,
                                requestedItems = mediaItems,
                                startIndex = startIndex,
                                startPositionMs = startPositionMs,
                                artAuthority = artAuthority,
                                offlineScope = offline,
                                context = localizedContext(),
                            )
                        }
                    }
                }

                // Commit only a current selection, on the same thread that delivers it to Media3.
                untouchedPhoneQueue = null
                putQueueBehind(resolved.items)
                val gen = queueGeneration.incrementAndGet()
                cancelEndlessJob()
                consecutiveEndlessFailures = 0
                lastEndlessFailureMs = 0L
                lastShuffleOrder = null
                val wantPinnedShuffle = resolved.shuffleEnabled ?: (player?.shuffleModeEnabled == true || preparedPin != null)
                continuation = when {
                    resolved.isResumption -> resolved.continuation
                    controller.packageName == packageName -> PlaybackContinuation.from(mediaItems.getOrNull(startIndex))
                    else -> null
                }
                if (resolved.isResumption) {
                    prepareRestoredShuffle(resolved.items, resolved.shuffleOrder)
                } else if (wantPinnedShuffle && resolved.items.isNotEmpty()) {
                    val pinStart = preparedPin
                        ?.takeIf { resolved.shuffleEnabled == null && it.expectedItemCount == resolved.items.size }
                        ?.startIndex
                        ?.coerceIn(0, resolved.items.lastIndex)
                        ?: resolved.startIndex.coerceIn(0, resolved.items.lastIndex)
                    pendingPinnedShuffleStart = PendingPinnedShuffle(
                        generation = gen,
                        startIndex = pinStart,
                        expectedItemCount = resolved.items.size,
                    )
                }
                resolved.shuffleEnabled?.let { player?.shuffleModeEnabled = it }
                MediaSession.MediaItemsWithStartPosition(
                    resolved.items,
                    resolved.startIndex,
                    resolved.startPositionMs,
                )
            }

        override fun onSearch(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            query: String,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<Void>> =
            serviceScope.future(Dispatchers.IO) {
                val error = AutoLibraryState.completeSearch(
                    load = {
                        val core = awaitCore() ?: return@completeSearch null
                        val offlineOnly = isOfflineBrowser(browser) || params?.isOffline == true || core.isOfflineOnly()
                        val items = MediaLibraryResolver.executeVoiceSearch(core, query, artAuthority, offlineOnly)
                        if (core !== coreOrNull()) return@completeSearch null
                        searchResultCache.put(query.trim().lowercase(), offlineOnly, items)
                        items.size
                    },
                    notify = { count ->
                        withContext(Dispatchers.Main.immediate) {
                            session.notifySearchResultChanged(browser, query, count, params)
                        }
                    },
                )
                if (error == null) LibraryResult.ofVoid(params) else LibraryResult.ofError(error)
            }

        override fun onGetSearchResult(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            query: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> =
            serviceScope.future(Dispatchers.IO) {
                // onSearch already waited for startup. Never wait a second time on a timeout.
                val core = coreOrNull() ?: return@future LibraryResult.ofError(AutoLibraryState.unavailable())
                val normalizedKey = query.trim().lowercase()
                val offlineOnly = isOfflineBrowser(browser) || params?.isOffline == true || core.isOfflineOnly()
                val items = searchResultCache.get(normalizedKey, offlineOnly)
                    ?: MediaLibraryResolver.executeVoiceSearch(core, query, artAuthority, offlineOnly).also {
                        searchResultCache.put(normalizedKey, offlineOnly, it)
                    }
                val paged = AutoBrowseTree.paginate(items, page, pageSize)
                LibraryResult.ofItemList(ImmutableList.copyOf(paged), params)
            }

        override fun onPlaybackResumption(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> =
            sessionPlayer.guardResumption(serviceScope.future(Dispatchers.Main.immediate) {
                if (sessionPlayer.isRejected(controller)) {
                    throw UnsupportedOperationException("Selection rejected")
                }
                val request = transportIntent.generation
                val localOnly = isOfflineBrowser(controller) || repository.playbackState.value.offlineOnly
                val restored = withContext(Dispatchers.IO) {
                    val core = awaitCore() ?: return@withContext null
                    PlaybackSessionStore.restoreSession(
                        core = core,
                        artAuthority = artAuthority,
                        offlineOnly = localOnly || core.isOfflineOnly(),
                    )
                } ?: throw UnsupportedOperationException("No persisted playback session to resume")
                if (!transportIntent.isCurrent(request)) {
                    throw UnsupportedOperationException("Playback resumption superseded")
                }
                putQueueBehind(restored.items)
                continuation = restored.continuation
                prepareRestoredShuffle(restored.items, restored.shuffleOrder)
                MediaSession.MediaItemsWithStartPosition(
                    restored.items,
                    restored.startIndex,
                    restored.startPositionMs,
                )
            }).also { result ->
                // System UI also asks for a recent item without starting playback. Let Media3
                // install any real car selection before the phone checks the player again.
                pendingResumptions.value++
                result.addListener({ pendingResumptions.value-- }, Dispatchers.Main.asExecutor())
            }

        override fun onCustomCommand(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            customCommand: SessionCommand,
            args: Bundle,
        ): ListenableFuture<SessionResult> = serviceScope.future(Dispatchers.Main.immediate) {
            val action = customCommand.customAction
            if (action == ACTION_RESTORE_PHONE_QUEUE && controller.packageName == packageName) {
                return@future restorePhoneQueue()
            }
            if (action == ACTION_SEEK_NON_SEEKABLE_STREAM) {
                val target = args.getLong(
                    EXTRA_SEEK_TARGET_MS,
                    customCommand.customExtras.getLong(EXTRA_SEEK_TARGET_MS, 0L),
                )
                val active = player ?: return@future SessionResult(SessionError.ERROR_INVALID_STATE)
                return@future seekStreamAt(active, target, args.getString(AutoBrowseTree.EXTRA_TRACK_ID))
            }
            if (action == AutoCustomActions.ACTION_PREPARE_PINNED_SHUFFLE) {
                return@future handlePreparePinnedShuffle(args, customCommand.customExtras)
            }
            if (action == AutoCustomActions.ACTION_LEAVE_PICKS) return@future leavePicks()
            if (isSleepTimerCustomAction(action)) {
                return@future handleSleepTimerCustomCommand(action, args, customCommand.customExtras)
            }
            if (isQueueCustomAction(action)) {
                val isReplace = action == AutoCustomActions.ACTION_REPLACE_UPCOMING
                val request = if (isReplace) {
                    supersedePlayback(queueReplaced = true, songStays = true)
                } else {
                    transportIntent.queueReplacementGeneration
                }
                val edit: suspend () -> SessionResult = {
                    queueCommandMutex.withLock {
                        fun isRequestCurrent(): Boolean =
                            if (isReplace) transportIntent.isCurrent(request) else transportIntent.isQueueCurrent(request)
                        if (!isRequestCurrent()) return@withLock SessionResult(SessionError.ERROR_INVALID_STATE)
                        val core = resolveCore()
                        if (!isRequestCurrent()) return@withLock SessionResult(SessionError.ERROR_INVALID_STATE)
                        handleQueueCustomCommand(action, args, customCommand.customExtras, core, request)
                    }
                }
                return@future if (isReplace) repository.whileQueueComes(edit) else edit()
            }
            if (isQueueCutAction(action)) {
                return@future handleQueueCutCommand(action, args)
            }
            if (isEndlessCustomAction(action)) {
                val core = resolveCore()
                return@future handleEndlessCustomCommand(action, args, customCommand.customExtras, core)
            }

            val displayed = trackButtons
            val localTrackId = if (controller.packageName == packageName) {
                args.getString(AutoBrowseTree.EXTRA_TRACK_ID)
            } else {
                null
            }
            if (decisionLock.isClosed) return@future SessionResult(SessionError.ERROR_INVALID_STATE)
            val boundAction = displayed.claim(action, localTrackId)
                ?: return@future SessionResult(SessionError.ERROR_INVALID_STATE)
            try {
                handleTrackAction(session, controller, displayed, boundAction)
            } finally {
                displayed.release()
            }
        }
    }

    internal suspend fun restorePhoneQueue(): SessionResult {
        val active = player ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        val core = coreOrNull() ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        val offline = repository.playbackState.value.offlineOnly || core.isOfflineOnly()
        // Only a fresh player is eligible. A clear, a car selection or a handoff wins even
        // when it is still resolving and Media3 has no items yet.
        suspend fun canRestore(): Boolean {
            pendingResumptions.first { it == 0 }
            return player === active && coreOrNull() === core &&
                transportIntent.generation == 0L && active.mediaItemCount == 0 && !active.playWhenReady &&
                offline == (repository.playbackState.value.offlineOnly || core.isOfflineOnly())
        }
        if (!canRestore()) return SessionResult(SessionError.INFO_CANCELLED)
        val restored = try {
            withContext(Dispatchers.IO) {
                PlaybackSessionStore.restoreSession(core, artAuthority, offlineOnly = offline)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            android.util.Log.w("SoulbeetMedia", "Could not read the phone queue", e)
            return SessionResult(SessionError.ERROR_IO)
        }
        if (!canRestore()) return SessionResult(SessionError.INFO_CANCELLED)
        if (restored != null) {
            continuation = restored.continuation
            prepareRestoredShuffle(restored.items, restored.shuffleOrder)
            installingPhoneQueue = true
            try {
                active.setMediaItems(restored.items, restored.startIndex, restored.startPositionMs)
            } finally {
                installingPhoneQueue = false
            }
            untouchedPhoneQueue = captureSessionSnapshot(active)
            restoredStreamPositionMs = restored.startPositionMs.takeIf { it >= 1_000L }
            repository.updatePlaybackStatus(
                isPlaying = false,
                isBuffering = false,
                positionMs = effectivePositionMs(active),
                durationMs = repository.playbackState.value.durationMs,
                playWhenReady = false,
            )
        }
        return SessionResult(SessionResult.RESULT_SUCCESS)
    }

    private val decisionLock = SongDecisionLock()

    private suspend fun handleTrackAction(
        session: MediaSession,
        controller: MediaSession.ControllerInfo,
        displayed: TrackActionBindings,
        action: String,
    ): SessionResult {
        val target = displayed.context ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        val currentPlayer = player ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        when (action) {
            AutoCustomActions.ACTION_START_RADIO,
            AutoCustomActions.ACTION_SKIP_DISCOVERY,
            AutoCustomActions.ACTION_DROP_DISCOVERY,
            AutoCustomActions.ACTION_DISLIKE_SKIP,
            -> repository.onMusicChosen?.invoke()
        }
        val radioRequest = if (action == AutoCustomActions.ACTION_START_RADIO) {
            supersedePlayback(queueReplaced = true, songStays = true)
        } else {
            0L
        }
        fun isCurrent() = player === currentPlayer && isTrackActionCurrent(
            action = action,
            displayed = displayed,
            activeButtons = trackButtons,
            activeContextGeneration = trackContextGeneration,
            currentTrackId = currentPlayer.currentMediaItem?.let { AutoBrowseTree.resolveTrackId(it) },
            transportIntent = transportIntent,
            radioRequest = radioRequest,
        )

        if (!isCurrent()) return SessionResult(SessionError.ERROR_INVALID_STATE)
        fun skip(): Boolean {
            val next = currentPlayer.nextMediaItemIndex
            if (next == C.INDEX_UNSET) {
                if (endPicks(currentPlayer)) return true
                currentPlayer.pause()
                return false
            }
            currentPlayer.seekTo(next, C.TIME_UNSET)
            return true
        }
        if (action == AutoCustomActions.ACTION_SKIP_DISCOVERY) {
            skip()
            decisionLock.close()
            return SessionResult(SessionResult.RESULT_SUCCESS)
        }
        val core = resolveCore()
        if (!isCurrent()) return SessionResult(SessionError.ERROR_INVALID_STATE)
        if (core == null) {
            val error = AutoLibraryState.unavailable()
            session.sendError(controller, error)
            return SessionResult(error.code)
        }

        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.IO,
            secondaryLibraryActionProvider = { repository.playbackState.value.librarySecondaryAction },
            currentTrackContextProvider = { currentTrackContext },
            isCurrent = ::isCurrent,
            canEnqueue = { canEnqueueTrackAction(action, displayed, transportIntent, radioRequest) },
            contextProvider = { localizedContext() },
            onUpdateTrackContext = { updated ->
                trackContextGeneration++
                if (updated != null && currentTrackContext?.isPendingDiscovery == true) {
                    confirmPreview(updated.trackId, updated.discoveryTrackId)
                    repository.updatePlay(scrobbleTracker.snapshot())
                }
                currentTrackContext = updated
                if (updated != null) {
                    repository.updateTrackContext(updated)
                    refreshActiveMetadata(updated)
                } else {
                    repository.clearActiveTrack()
                }
            },
            onRefreshCustomLayout = {
                publishControllerCustomLayouts(
                    trackContext = currentTrackContext,
                    secondaryAction = repository.playbackState.value.librarySecondaryAction,
                )
            },
            onSkipToNext = ::skip,
            onRemoveTrackFromQueue = { trackId ->
                // There is no Undo here, and the queue behind New picks can come back in this call.
                repository.songIsGone(trackId)
                cutQueue(currentPlayer, key = null, QueuePick.Copies(trackId))
                currentPlayer.mediaItemCount > 0
            },
            onStartTrackRadio = { seedTrackId ->
                repository.whileQueueComes { startArtistRadioForTrack(core, seedTrackId, radioRequest) }
            },
            onMutationEnqueued = {
                runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(applicationContext) }
            },
            onJoinedLibrary = { sessionPlayer.said.say(localizedContext().getString(R.string.auto_starred_and_added)) },
        )

        val result = handler.handle(action)
        // Another button or another song stands under the finger now.
        if (result.resultCode == SessionResult.RESULT_SUCCESS && action in AutoCustomActions.MOVES_THE_BUTTONS) {
            decisionLock.close()
        }
        if (result.resultCode != SessionResult.RESULT_SUCCESS && isCurrent()) {
            val message = result.extras.getString(AutoCustomActions.EXTRA_ERROR_MESSAGE)
                ?: localizedContext().getString(R.string.player_change_not_saved)
            session.sendError(controller, SessionError(result.resultCode, message))
        }
        return result
    }

    private val playerListener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            val currentPlayer = this@SoulbeetMediaLibraryService.player ?: return
            if (player !== currentPlayer) return
            repository.sourceLost = sessionPlayer.lostSource
            if (sessionPlayer.lostSource || sessionPlayer.said.text != null ||
                repository.playbackState.value.notice != null
            ) {
                sessionPlayer.publishNotice()
            }
            if (behindPicks.isWaiting && events.contains(Player.EVENT_AVAILABLE_COMMANDS_CHANGED)) {
                sessionPlayer.publishCommands()
            }
            if (events.containsAny(
                    Player.EVENT_TIMELINE_CHANGED,
                    Player.EVENT_MEDIA_ITEM_TRANSITION,
                    Player.EVENT_PLAYBACK_STATE_CHANGED,
                )
            ) {
                repository.sequentialTrackId = currentPlayer.currentMediaItem
                    ?.let { AutoBrowseTree.resolveTrackId(it) }
                    ?.takeIf { currentPlayer !is OutputPlayer && dataSourceFactory?.isSequential(it) == true }
            }
            if (currentPlayer !is OutputPlayer && events.contains(Player.EVENT_TRACKS_CHANGED) &&
                PlaybackErrorPolicy.isSilent(currentPlayer.currentTracks) &&
                !playConverted(currentPlayer, noDecoder = true)
            ) {
                leaveSilentSong(currentPlayer)
            }
            // Process the final window after any track transition or newer seek in this event batch.
            if (restoredStreamPositionMs != null && currentPlayer.playbackState != Player.STATE_IDLE &&
                events.contains(Player.EVENT_TIMELINE_CHANGED)
            ) {
                val timeline = currentPlayer.currentTimeline
                val index = currentPlayer.currentMediaItemIndex
                if (index in 0 until timeline.windowCount) {
                    val window = timeline.getWindow(index, Timeline.Window())
                    val trackId = AutoBrowseTree.resolveTrackId(window.mediaItem)
                    val streaming = dataSourceFactory?.isPinnedLocalFile(trackId) == false
                    takeStreamResumePosition(window, streaming)?.let { target ->
                        seekStreamAt(currentPlayer, target, trackId, fromRestore = true)
                    }
                }
            }
            // Capture the final order after all synchronous queue edits, including Endless moves.
            val shouldSave = playlistEdited || events.containsAny(
                Player.EVENT_MEDIA_ITEM_TRANSITION,
                Player.EVENT_SHUFFLE_MODE_ENABLED_CHANGED,
                Player.EVENT_POSITION_DISCONTINUITY,
                Player.EVENT_IS_PLAYING_CHANGED,
            )
            playlistEdited = false
            if (shouldSave && !installingPhoneQueue) {
                persistSessionDetached(coreOrNull(), captureSessionSnapshot(currentPlayer))
            }
        }

        override fun onPositionDiscontinuity(
            oldPosition: Player.PositionInfo,
            newPosition: Player.PositionInfo,
            reason: Int,
        ) {
            if (reason == Player.DISCONTINUITY_REASON_SEEK) {
                restoredStreamPositionMs = newPosition.positionMs.takeIf {
                    player?.playbackState == Player.STATE_IDLE && !isReloadingForTimeOffset && it >= 1_000L
                }?.plus(streamBaseOffsetMs)
            }
            if (oldPosition.mediaItemIndex != newPosition.mediaItemIndex ||
                oldPosition.mediaItem?.mediaId != newPosition.mediaItem?.mediaId
            ) {
                pendingTransitionPrevTrackId = oldPosition.mediaItem
                    ?.let { AutoBrowseTree.resolveTrackId(it) }
                    ?.takeIf { it.isNotBlank() }
                    ?: lastActiveTrackId
                pendingTransitionPrevPositionMs =
                    (oldPosition.positionMs.coerceAtLeast(0L) + streamBaseOffsetMs).coerceAtLeast(0L)
                pendingTransitionPrevDurationMs = oldPosition.mediaItem?.mediaMetadata?.durationMs
                    ?.takeIf { it > 0L }
                    ?: lastActiveTrackDurationMs
            } else {
                val currentPlayer = player ?: return
                val durMs = repository.effectiveDurationMs(currentPlayer.duration)
                val posMs = (newPosition.positionMs.coerceAtLeast(0L) + streamBaseOffsetMs).coerceAtLeast(0L)
                val bufferedMs = effectiveBufferedPositionMs(currentPlayer)
                lastActivePositionMs = posMs
                if (durMs > 0L) lastActiveTrackDurationMs = durMs
                repository.updatePlaybackStatus(
                    isPlaying = currentPlayer.isPlaying,
                    isBuffering = currentPlayer.playbackState == Player.STATE_BUFFERING,
                    positionMs = posMs,
                    durationMs = durMs,
                    bufferedPositionMs = bufferedMs,
                    isCurrentItemSeekable = currentPlayer.isCurrentMediaItemSeekable,
                    playWhenReady = currentPlayer.playWhenReady,
                )
            }
        }

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val currentPlayer = player ?: return
            restoredStreamPositionMs = null
            supersedePlayback(transitionReason = reason)
            sleepTimerController?.onMediaItemTransition(reason)
            handleTrackTransition(currentPlayer, mediaItem, reason)
        }

        override fun onTimelineChanged(timeline: Timeline, reason: Int) {
            val currentPlayer = player ?: return
            if (reason == Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED) {
                playlistEdited = true
                // A fresh service can be empty before a host asks to resume. Only clear a
                // previously populated player, and enqueue the clear before teardown can run.
                if (hadLiveQueue && currentPlayer.mediaItemCount == 0) {
                    untouchedPhoneQueue = null
                    persistSessionDetached(coreOrNull(), SessionSnapshot.CLEARED)
                    serviceScope.launch {
                        PlaybackSessionStore.awaitPendingSave()
                        if (player?.mediaItemCount != 0) return@launch
                        val session = mediaLibrarySession ?: return@launch
                        val recent = AutoBrowseTree.recentRootMediaItem()
                        session.notifyChildrenChanged(recent.mediaId, 0, null)
                        session.notifyChildrenChanged(AutoBrowseTree.scopedItem(recent, true).mediaId, 0, null)
                        notifyAutoMixTabsChanged()
                    }
                }
                hadLiveQueue = currentPlayer.mediaItemCount > 0
                applyRestoredShuffle(currentPlayer)
            }
            val pendingPin = pendingPinnedShuffleStart
            when (
                evaluatePendingPinnedShuffle(
                    pending = pendingPin,
                    currentGeneration = queueGeneration.get(),
                    timelineChangeReason = reason,
                    currentMediaItemCount = currentPlayer.mediaItemCount,
                )
            ) {
                PendingPinnedShuffleDecision.CLEAR_STALE -> {
                    pendingPinnedShuffleStart = null
                }
                PendingPinnedShuffleDecision.APPLY -> {
                    pendingPinnedShuffleStart = null
                    if (pendingPin != null && currentPlayer.shuffleModeEnabled && !isApplyingCustomShuffleOrder) {
                        val pinnedIdx = pendingPin.startIndex.coerceIn(0, currentPlayer.mediaItemCount - 1)
                        val endlessIndices = collectEndlessRawIndices(currentPlayer)
                        queueCuts.onShuffled()
                        val order = ShuffleOrderHelper.buildFreshShuffleOrder(
                            count = currentPlayer.mediaItemCount,
                            currentIndex = pinnedIdx,
                            endlessIndices = endlessIndices,
                        )
                        applyCustomShuffleOrder(currentPlayer, order)
                    }
                }
                PendingPinnedShuffleDecision.NONE,
                PendingPinnedShuffleDecision.DEFER,
                -> Unit
            }
            syncRepositoryQueueFromPlayer(currentPlayer)
            if (currentPlayer.mediaItemCount == 0) {
                if (!isCuttingQueue) behindPicks.forget()
                supersedePlayback(queueReplaced = true)
                queueGeneration.incrementAndGet()
                cancelEndlessJob()
                pendingAutoResumeOnEndlessAppend = false
                lastShuffleOrder = null
                pendingPinnedShuffleStart = null
                lastActiveTrackId = null
                lastActiveTrackDurationMs = 0L
                lastActivePositionMs = 0L
            } else if (!isMutatingEndlessTail) {
                maybeTriggerEndlessRefill(currentPlayer, autoResumeIfEnded = false)
            }
        }

        override fun onShuffleModeEnabledChanged(shuffleModeEnabled: Boolean) {
            val currentPlayer = player ?: return
            if (!shuffleModeEnabled) {
                pendingPinnedShuffleStart = null
            }
            val hasActivePendingPin = pendingPinnedShuffleStart?.generation == queueGeneration.get()
            val restored = enablingRestoredShuffle
            enablingRestoredShuffle = false
            if (shuffleModeEnabled && !restored && !isApplyingCustomShuffleOrder &&
                !hasActivePendingPin && currentPlayer.mediaItemCount > 0
            ) {
                val curIdx = currentPlayer.currentMediaItemIndex.coerceIn(0, currentPlayer.mediaItemCount - 1)
                val endlessIndices = collectEndlessRawIndices(currentPlayer)
                queueCuts.onShuffled()
                val order = ShuffleOrderHelper.buildFreshShuffleOrder(
                    count = currentPlayer.mediaItemCount,
                    currentIndex = curIdx,
                    endlessIndices = endlessIndices,
                    previousOrder = lastShuffleOrder,
                )
                applyCustomShuffleOrder(currentPlayer, order)
            }
            updateReplayGainTarget(currentPlayer)
            syncRepositoryQueueFromPlayer(currentPlayer)
            maybeTriggerEndlessRefill(currentPlayer, autoResumeIfEnded = false)
        }

        override fun onRepeatModeChanged(repeatMode: Int) {
            val currentPlayer = player ?: return
            if (repeatMode == Player.REPEAT_MODE_OFF) {
                maybeTriggerEndlessRefill(
                    currentPlayer = currentPlayer,
                    autoResumeIfEnded = currentPlayer.playbackState == Player.STATE_ENDED,
                )
            }
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            val currentPlayer = player ?: return
            val currentState = repository.playbackState.value
            val durMs = repository.effectiveDurationMs(currentPlayer.duration)
            val posMs = effectivePositionMs(currentPlayer)
            val bufferedMs = effectiveBufferedPositionMs(currentPlayer)
            lastActivePositionMs = posMs
            if (durMs > 0L) lastActiveTrackDurationMs = durMs
            val reportedPosMs = if (
                currentPlayer.playbackState == Player.STATE_BUFFERING && currentState.isSeekPending
            ) {
                currentState.positionMs
            } else {
                posMs
            }
            repository.updatePlaybackStatus(
                isPlaying = isPlaying,
                isBuffering = currentPlayer.playbackState == Player.STATE_BUFFERING,
                positionMs = reportedPosMs,
                durationMs = durMs,
                bufferedPositionMs = bufferedMs,
                isCurrentItemSeekable = currentPlayer.isCurrentMediaItemSeekable,
                playWhenReady = currentPlayer.playWhenReady,
            )

            scrobbleTracker.onPlayingStateChanged(isPlaying, durMs)?.let(::dispatchScrobbleEvent)
            repository.updatePlay(scrobbleTracker.snapshot())

            if (isPlaying) {
                behindPicks.isOver = false
                if (untouchedPhoneQueue != null) maybeTriggerEndlessRefill(currentPlayer, autoResumeIfEnded = false)
                pendingAutoResumeOnEndlessAppend = false
                repository.setNotice(null)
                startProgressPolling()
            } else {
                progressPollingJob?.cancel()
                progressPollingJob = null
            }
        }

        override fun onPlaybackSuppressionReasonChanged(playbackSuppressionReason: Int) {
            if (playbackSuppressionReason == Player.PLAYBACK_SUPPRESSION_REASON_NONE) return
            val waited = waitsForAttempt
            supersedePlayback()
            if (waited) player?.let { failPlayback(it, retryCause) }
        }

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            repository.observePlayWhenReady(playWhenReady, reason)
            val notice = repository.playbackState.value.notice
            if (!playWhenReady) {
                supersedePlayback()
                if (notice !is PlaybackNotice.Failed) repository.setNotice(null)
            } else if (notice is PlaybackNotice.Failed) {
                repository.setNotice(PlaybackNotice.Retrying)
            }
            val currentPlayer = player ?: return
            val currentState = repository.playbackState.value
            val durMs = repository.effectiveDurationMs(currentPlayer.duration)
            val posMs = effectivePositionMs(currentPlayer)
            val reportedPosMs = if (
                currentPlayer.playbackState == Player.STATE_BUFFERING && currentState.isSeekPending
            ) {
                currentState.positionMs
            } else {
                posMs
            }
            repository.updatePlaybackStatus(
                isPlaying = currentPlayer.isPlaying,
                isBuffering = currentPlayer.playbackState == Player.STATE_BUFFERING,
                positionMs = reportedPosMs,
                durationMs = durMs,
                bufferedPositionMs = effectiveBufferedPositionMs(currentPlayer),
                isCurrentItemSeekable = currentPlayer.isCurrentMediaItemSeekable,
                playWhenReady = playWhenReady,
            )
        }

        override fun onPlaybackStateChanged(playbackState: Int) {
            val currentPlayer = player ?: return
            if (playbackState == Player.STATE_READY) repository.awaitingFullStream = false
            // After an error this comes late: the song may be open again by now.
            val isIdle = playbackState == Player.STATE_IDLE && currentPlayer.playbackState == Player.STATE_IDLE
            if (isIdle && !isReloadingForTimeOffset) {
                if (!stageIdleStreamPosition(currentPlayer, effectivePositionMs(currentPlayer))) {
                    clearStreamBaseOffset()
                }
            }
            val currentState = repository.playbackState.value
            val durMs = repository.effectiveDurationMs(currentPlayer.duration)
            val posMs = effectivePositionMs(currentPlayer)
            val bufferedMs = effectiveBufferedPositionMs(currentPlayer)
            lastActivePositionMs = posMs
            if (durMs > 0L) lastActiveTrackDurationMs = durMs
            val reportedPosMs = if (
                playbackState == Player.STATE_BUFFERING && currentState.isSeekPending
            ) {
                currentState.positionMs
            } else {
                posMs
            }
            repository.updatePlaybackStatus(
                isPlaying = currentPlayer.isPlaying,
                isBuffering = playbackState == Player.STATE_BUFFERING,
                positionMs = reportedPosMs,
                durationMs = durMs,
                bufferedPositionMs = bufferedMs,
                isSeekPending = if (playbackState == Player.STATE_IDLE || playbackState == Player.STATE_ENDED) {
                    false
                } else {
                    null
                },
                isCurrentItemSeekable = currentPlayer.isCurrentMediaItemSeekable,
                playWhenReady = currentPlayer.playWhenReady,
            )
            val endedDueToSleepTimer = playbackState == Player.STATE_ENDED &&
                sleepTimerController?.state?.value?.mode == SleepTimerMode.END_OF_TRACK
            if (endedDueToSleepTimer) {
                sleepTimerController?.onPlaybackEnded()
            }
            // Also when the sleep timer paused it at this end. A cut brings the queue back itself.
            if (playbackState == Player.STATE_ENDED && !isCuttingQueue && endPicks(currentPlayer)) return
            if (playbackState == Player.STATE_ENDED &&
                currentPlayer.playWhenReady &&
                !endedDueToSleepTimer &&
                endlessEnabled &&
                currentPlayer.repeatMode == Player.REPEAT_MODE_OFF &&
                !repository.playbackState.value.isRemoteControlling &&
                currentPlayer.mediaItemCount > 0
            ) {
                pendingAutoResumeOnEndlessAppend = true
                maybeTriggerEndlessRefill(currentPlayer, autoResumeIfEnded = true)
            }
        }

        override fun onPlayerError(error: PlaybackException) {
            val currentPlayer = player ?: return
            if (!currentPlayer.playWhenReady) return
            if (currentPlayer.hasLeftSongOf(error)) {
                // The player stopped all the same, and nobody has asked for the current song yet.
                if (currentPlayer.mediaItemCount > 0) currentPlayer.prepare()
                return
            }
            // The listener asked for this song, so only the listener decides what comes next.
            val asked = repository.playbackState.value.notice == PlaybackNotice.Retrying
            val core = coreOrNull() ?: run {
                val signedOut = SoulbeetCoreProvider.isExplicitlyUnconfigured()
                failPlayback(currentPlayer, if (signedOut) PlaybackFailure.NO_SERVER else PlaybackFailure.LOAD)
                return
            }
            if (PlaybackErrorPolicy.isFormatFailure(error) && playConverted(currentPlayer, noDecoder = false)) return
            val offline = offlinePlayback(currentPlayer) || core.isOfflineOnly()
            val online = isDeviceOnline()
            val offlineOnly = repository.playbackState.value.offlineOnly || core.isOfflineOnly()
            val failure = playbackFailureOf(error, offlineOnly, online)
            if (currentPlayer.playbackSuppressionReason != Player.PLAYBACK_SUPPRESSION_REASON_NONE) {
                failPlayback(currentPlayer, failure)
                return
            }
            if (!asked && !offline && PlaybackErrorPolicy.shouldRetry(failure)) {
                val delayMs = automaticAttempts.nextDelayMs(effectivePositionMs(currentPlayer))
                if (delayMs != null) {
                    tryAgainAfter(currentPlayer, failure, delayMs)
                    return
                }
            }
            if (!asked && PlaybackErrorPolicy.shouldSkipToCachedTrack(error, failure, offline)) {
                val message = if (failure == PlaybackFailure.LOAD && error.cause !is OfflineTrackUnavailableException) {
                    R.string.player_skipped_broken
                } else {
                    R.string.player_skipped_to_saved
                }
                skipToNextCachedTrack(currentPlayer, core, failure, message)
            } else {
                failPlayback(currentPlayer, failure)
            }
        }
    }

    private fun handleTrackTransition(
        currentPlayer: Player,
        mediaItem: MediaItem?,
        reason: Int = Player.MEDIA_ITEM_TRANSITION_REASON_AUTO,
    ) {
        announcement?.cancel()
        scrobbleTracker.onPlayingStateChanged(false)?.let(::dispatchScrobbleEvent)
        val resume = continuation
        continuation = null
        val prevTrackId = pendingTransitionPrevTrackId ?: lastActiveTrackId
        val prevPositionMs = pendingTransitionPrevPositionMs ?: lastActivePositionMs
        val prevDurationMs = pendingTransitionPrevDurationMs ?: lastActiveTrackDurationMs
        pendingTransitionPrevTrackId = null
        pendingTransitionPrevPositionMs = null
        pendingTransitionPrevDurationMs = null

        if (!prevTrackId.isNullOrBlank() &&
            EndlessQueueHelper.isEarlySkip(reason, prevPositionMs, prevDurationMs)
        ) {
            EndlessQueueHelper.recordBoundedRecent(recentSkippedIds, prevTrackId)
        }

        sessionPlayer.said.forget()
        clearStreamBaseOffset()
        trackRefreshJob?.cancel()
        trackRefreshJob = null
        val expectedGeneration = ++trackContextGeneration

        val baseContext = AutoCustomActions.contextFromMediaItem(mediaItem)
        currentTrackContext = baseContext
        publishControllerCustomLayouts(
            trackContext = baseContext,
            secondaryAction = repository.playbackState.value.librarySecondaryAction,
        )

        if (mediaItem == null || baseContext == null) {
            queueGeneration.incrementAndGet()
            cancelEndlessJob()
            pendingAutoResumeOnEndlessAppend = false
            lastActiveTrackId = null
            lastActiveTrackDurationMs = 0L
            lastActivePositionMs = 0L
            currentTrackReplayGain = null
            currentTrackIsAlbumContext = false
            replayGainAudioProcessor.setTargetGain(1.0f)
            scrobbleTracker.reset()
            repository.clearActiveTrack()
            return
        }

        val queueIds = extractQueueTrackIds(currentPlayer)
        val queueMetas = extractQueueTrackMetas(currentPlayer)
        val activeShuffleOrder = if (currentPlayer.shuffleModeEnabled) {
            ShuffleOrderHelper.extractShuffleOrder(currentPlayer).toList()
        } else {
            emptyList()
        }
        val currentIdx = currentPlayer.currentMediaItemIndex.coerceAtLeast(0)
        val extras = mediaItem.mediaMetadata.extras
        currentTrackReplayGain = AutoBrowseTree.replayGainFromExtras(extras)
        currentTrackIsAlbumContext = AutoBrowseTree.isAlbumContextFromExtras(extras)
        updateReplayGainTarget(currentPlayer)
        val durationMs = mediaItem.mediaMetadata.durationMs
            ?: currentPlayer.duration.takeIf { it > 0L }
            ?: 0L

        lastActiveTrackId = baseContext.trackId
        lastActiveTrackDurationMs = durationMs
        lastActivePositionMs = effectivePositionMs(currentPlayer)
        pendingAutoResumeOnEndlessAppend = false
        consecutiveEndlessFailures = 0
        lastEndlessFailureMs = 0L
        EndlessQueueHelper.recordBoundedRecent(recentPlayedIds, baseContext.trackId)
        EndlessQueueHelper.recordBoundedHistory(sessionHistoryIds, baseContext.trackId)

        scrobbleTracker.onTrackStarted(
            trackId = baseContext.trackId,
            durationMs = durationMs,
            isPlaying = currentPlayer.isPlaying,
            // A queued preview may have been kept during an earlier occurrence.
            isPendingDiscovery = true.takeIf { resume?.wasPreview == true },
            discoveryTrackId = baseContext.discoveryTrackId,
            resumed = resume != null,
            activePlay = resume?.activePlay,
        )

        val resolvedOfflineCached = dataSourceFactory?.isPinnedLocalFile(baseContext.trackId)
            ?: (extras?.getBoolean(AutoBrowseTree.EXTRA_IS_OFFLINE_CACHED, false) ?: false)

        repository.updateActiveTrack(
            trackId = baseContext.trackId,
            activePlay = scrobbleTracker.snapshot(),
            title = mediaItem.mediaMetadata.title?.toString().orEmpty(),
            artist = mediaItem.mediaMetadata.artist?.toString().orEmpty(),
            album = extras?.getString(AutoBrowseTree.EXTRA_RAW_ALBUM_NAME)
                ?: mediaItem.mediaMetadata.albumTitle?.toString().orEmpty(),
            coverArtId = extras?.getString(AutoBrowseTree.EXTRA_COVER_ART_ID),
            durationMs = durationMs,
            queueTrackIds = queueIds,
            currentIndex = currentIdx,
            isPendingDiscovery = baseContext.isPendingDiscovery,
            isSeasonal = baseContext.isSeasonal,
            isStarred = baseContext.isStarred,
            userRating = baseContext.userRating,
            isOfflineCached = resolvedOfflineCached,
            sourceLabel = extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL),
            queueTrackMetas = queueMetas,
            shuffleOrder = activeShuffleOrder,
        )

        maybeTriggerEndlessRefill(currentPlayer, autoResumeIfEnded = false)

        val core = coreOrNull() ?: return

        // Collect cover art IDs for current + next 2 tracks (in shuffle order when shuffled)
        // for headless Android Auto art prefetch.
        val upcomingCoverArtIds = buildList {
            if (currentPlayer.shuffleModeEnabled && activeShuffleOrder.size == currentPlayer.mediaItemCount) {
                val curPos = activeShuffleOrder.indexOf(currentIdx).coerceAtLeast(0)
                for (pos in curPos..minOf(curPos + 2, activeShuffleOrder.lastIndex)) {
                    val rawIdx = activeShuffleOrder[pos]
                    if (rawIdx in 0 until currentPlayer.mediaItemCount) {
                        currentPlayer.getMediaItemAt(rawIdx).mediaMetadata.extras
                            ?.getString(AutoBrowseTree.EXTRA_COVER_ART_ID)
                            ?.takeIf { it.isNotBlank() }
                            ?.let { add(it) }
                    }
                }
            } else {
                for (idx in currentIdx..minOf(currentIdx + 2, currentPlayer.mediaItemCount - 1)) {
                    currentPlayer.getMediaItemAt(idx).mediaMetadata.extras
                        ?.getString(AutoBrowseTree.EXTRA_COVER_ART_ID)
                        ?.takeIf { it.isNotBlank() }
                        ?.let { add(it) }
                }
            }
        }
        val prefetchQueueIds: List<String>
        val prefetchCursorIdx: Int
        if (currentPlayer.shuffleModeEnabled && activeShuffleOrder.size == queueIds.size) {
            prefetchQueueIds = activeShuffleOrder.map { queueIds[it] }
            prefetchCursorIdx = activeShuffleOrder.indexOf(currentIdx).coerceAtLeast(0)
        } else {
            prefetchQueueIds = queueIds
            prefetchCursorIdx = currentIdx
        }

        val deferPrefetch = installingPhoneQueue
        trackRefreshJob = serviceScope.launch(Dispatchers.IO) {
            val initialSync = repository.mixesSyncVersion.value
            val freshTrack = runCatching { core.getTrack(baseContext.trackId) }.getOrNull()
            if (freshTrack != null) {
                val refreshedContext = MediaLibraryResolver.refreshTrackActionContext(
                    core = core,
                    baseContext = baseContext,
                    freshTrack = freshTrack,
                )
                val freshRg = ReplayGainMetadata(
                    trackGain = freshTrack.rgTrackGain,
                    albumGain = freshTrack.rgAlbumGain,
                    trackPeak = freshTrack.rgTrackPeak,
                    albumPeak = freshTrack.rgAlbumPeak,
                ).takeUnless { it.isEmpty() }
                withContext(Dispatchers.Main.immediate) {
                    if (trackContextGeneration == expectedGeneration && coreOrNull() === core &&
                        currentTrackContext?.trackId == refreshedContext.trackId
                    ) {
                        // A decision made while the song was read is newer than the answer.
                        val decided = currentTrackContext?.takeUnless { it.sameControls(baseContext) }
                        val shownContext = decided?.copy(discoveryTrackId = refreshedContext.discoveryTrackId)
                            ?: refreshedContext
                        currentTrackContext = shownContext
                        if (freshRg != null) {
                            currentTrackReplayGain = freshRg
                            updateReplayGainTarget(player)
                        }
                        if (refreshedContext.isPendingDiscovery || freshTrack.isDiscovery) {
                            confirmPreview(
                                refreshedContext.trackId,
                                refreshedContext.discoveryTrackId,
                            )
                        }
                        scrobbleTracker.onTick()?.let(::dispatchScrobbleEvent)
                        repository.updatePlay(scrobbleTracker.snapshot())
                        repository.updateTrackContext(shownContext)
                        refreshActiveMetadata(shownContext)
                        publishControllerCustomLayouts(
                            trackContext = shownContext,
                            secondaryAction = repository.playbackState.value.librarySecondaryAction,
                        )
                    }
                }
            }

            if (freshTrack == null && baseContext.isPendingDiscovery) {
                withContext(Dispatchers.Main.immediate) {
                    if (trackContextGeneration == expectedGeneration && coreOrNull() === core) {
                        confirmPreview(baseContext.trackId, baseContext.discoveryTrackId)
                        repository.updatePlay(scrobbleTracker.snapshot())
                    }
                }
            } else if (freshTrack?.isDiscovery != true) {
                launch { resolvePlayOrigin(core, baseContext.trackId, expectedGeneration, initialSync) }
            }
            if (deferPrefetch) repository.playbackState.first { it.isPlaying }
            if (!core.isOfflineOnly() && extras?.getBoolean(AutoBrowseTree.EXTRA_OFFLINE_ONLY) != true) {
                if (upcomingCoverArtIds.isNotEmpty()) {
                    prefetchCoverArtAsync(core, upcomingCoverArtIds)
                }
                if (prefetchQueueIds.isNotEmpty() && repository.playbackState.value.castName == null) {
                    runCatching {
                        networkQualityMonitor?.prefetch { unmetered ->
                            val effectiveQuality = resolveEffectiveAudioQuality(
                                profileKey = repository.playbackState.value.qualityProfileKey,
                                isUnmetered = unmetered,
                            )
                            core.prefetchQueue(
                                queueTrackIds = prefetchQueueIds,
                                currentIndex = prefetchCursorIdx.toUInt(),
                                profile = effectiveQuality,
                                isWifi = unmetered,
                            )
                        }
                    }
                }
            }
        }
    }

    private fun confirmPreview(trackId: String, discoveryTrackId: String? = null) {
        val firstConfirmation = !scrobbleTracker.isCurrentTrackDiscovery()
        scrobbleTracker.markPendingDiscovery(trackId, discoveryTrackId)
        if (firstConfirmation && scrobbleTracker.snapshot() != null) {
            persistSessionDetached(coreOrNull(), captureSessionSnapshot(player))
        }
    }

    private suspend fun resolvePlayOrigin(core: CoreClient, trackId: String, generation: Long, initialSync: Long) {
        var sync = initialSync
        while (true) {
            val preview = runCatching { core.classifyDiscovery(trackId) }.getOrNull()
            val row = if (preview != true) null else runCatching { core.listDiscoveryTriage(pendingOnly = true) }
                .getOrNull()?.firstOrNull { it.songId == trackId }
            val retry = withContext(Dispatchers.Main.immediate) {
                val context = currentTrackContext
                if (trackContextGeneration != generation || context?.trackId != trackId ||
                    coreOrNull() !== core || !scrobbleTracker.awaitingClassification()
                ) return@withContext false
                if (preview == null) return@withContext true
                // The queue may be older than the decision, and a song in the library has no row here.
                val isAdded = !preview && context.isSeasonal
                if (preview) confirmPreview(trackId) else scrobbleTracker.markLibraryTrack(trackId)
                if (preview || isAdded) {
                    // The server does not say if the song is seasonal. Without its row here nobody is asked.
                    val updated = when {
                        isAdded -> context.copy(isSeasonal = false)
                        row == null -> context
                        else -> context.copy(isPendingDiscovery = !row.isSeasonal, isSeasonal = row.isSeasonal)
                    }
                    currentTrackContext = updated
                    repository.updateTrackContext(updated)
                    refreshActiveMetadata(updated)
                    publishControllerCustomLayouts(updated, repository.playbackState.value.librarySecondaryAction)
                }
                scrobbleTracker.onTick()?.let(::dispatchScrobbleEvent)
                repository.updatePlay(scrobbleTracker.snapshot())
                false
            }
            if (!retry) return
            sync = repository.mixesSyncVersion.first { it != sync }
        }
    }

    private fun transport(output: Player) = SessionTransportPlayer(
        output,
        currentController = { mediaLibrarySession?.controllerForCurrentRequest },
        onIdlePause = { supersedePlayback() },
        onIdleSeek = { targetMs -> stageIdleStreamPosition(output, targetMs) },
        onQueueCleared = {
            dataSourceFactory?.clearAllPinnedSources()
            supersedePlayback(queueReplaced = true)
            behindPicks.forget()
        },
        queueFollows = { behindPicks.isWaiting && !behindPicksHasToWait },
        onNextAfterLast = { QueueBehindPicks.isLast(output) && endPicks(output) },
    )

    private fun canCast() = !offlinePlayback(player) && !repository.playbackState.value.isRemoteControlling &&
        coreOrNull()?.isOfflineOnly() == false && application is CastLibrary

    private fun startCast(receiver: Receiver) {
        val active = player ?: return
        val position = effectivePositionMs(active)
        resetTransientRetryState()
        restoredStreamPositionMs = null
        clearStreamBaseOffset()
        dataSourceFactory?.clearAllPinnedSources()
        repository.sequentialTrackId = null
        local.removeListener(playerListener)
        val output = OutputPlayer(local, serviceScope, ::castSource, onFailure = {
            repository.cast?.end()
            repository.setNotice(PlaybackNotice.Failed(PlaybackFailure.LOAD))
        })
        player = output
        output.addListener(playerListener)
        sessionPlayer = transport(output)
        output.connect(receiver, position)
        mediaLibrarySession?.setPlayer(sessionPlayer)
    }

    private fun stopCast() {
        val active = player as? OutputPlayer ?: return
        announcement?.cancel()
        restoredStreamPositionMs = active.currentPosition.takeIf { it >= 1_000L }
        active.disconnect()
        active.removeListener(playerListener)
        player = local
        local.addListener(playerListener)
        sessionPlayer = localTransport
        sessionPlayer.takeOver()
        sessionPlayer.showNotice(null, failed = false)
        mediaLibrarySession?.setPlayer(sessionPlayer)
    }

    private suspend fun castSource(song: String, convert: Boolean): CastSource {
        val core = checkNotNull(coreOrNull())
        check(canCast())
        val mime = if (convert) null else when (core.getTrack(song)?.suffix?.lowercase()) {
            "flac" -> "audio/flac"
            "mp3" -> "audio/mpeg"
            "wav" -> "audio/wav"
            "ogg", "opus" -> "audio/ogg"
            else -> null
        }
        val url = (application as CastLibrary).castUrl(core, song, raw = mime != null)
        check(coreOrNull() === core && canCast())
        return CastSource(url, mime ?: "audio/mpeg", converted = mime == null)
    }

    private var announcedPlay: String? = null
    private var announcement: Job? = null

    private fun announceCast() {
        val play = scrobbleTracker.snapshot() ?: return
        if (play.isPreview != false || play.playId == announcedPlay || announcement?.isActive == true || !canCast()) return
        val core = coreOrNull() ?: return
        announcement = serviceScope.launch {
            // A live announcement is best effort. Never enqueue it or retry a network failure on every tick.
            val attempted = try {
                (application as CastLibrary).announceCast(core, play.songId, play.playId)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                true
            }
            if (attempted) announcedPlay = play.playId
        }
    }

    private fun startProgressPolling() {
        progressPollingJob?.cancel()
        progressPollingJob = serviceScope.launch {
            while (isActive) {
                val currentPlayer = player ?: break
                val currentState = repository.playbackState.value
                val posMs = effectivePositionMs(currentPlayer)
                val bufferedMs = effectiveBufferedPositionMs(currentPlayer)
                val durMs = repository.effectiveDurationMs(currentPlayer.duration)
                lastActivePositionMs = posMs
                if (durMs > 0L) lastActiveTrackDurationMs = durMs

                val reportedPosMs = if (currentState.isSeekPending) {
                    currentState.positionMs
                } else {
                    posMs
                }
                val event = scrobbleTracker.onTick(currentPlayer.isPlaying, durMs)
                if (currentPlayer is OutputPlayer && currentPlayer.isPlaying) announceCast()
                repository.updatePlaybackStatus(
                    activePlay = scrobbleTracker.snapshot(),
                    isPlaying = currentPlayer.isPlaying,
                    isBuffering = currentPlayer.playbackState == Player.STATE_BUFFERING,
                    positionMs = reportedPosMs,
                    durationMs = durMs,
                    bufferedPositionMs = bufferedMs,
                    isCurrentItemSeekable = currentPlayer.isCurrentMediaItemSeekable,
                    playWhenReady = currentPlayer.playWhenReady,
                )

                event?.let(::dispatchScrobbleEvent)

                delay(PROGRESS_POLL_INTERVAL_MS)
            }
        }
    }

    private fun setStreamBaseOffset(offsetMs: Long, sameTrack: Boolean = true) {
        val clamped = offsetMs.coerceAtLeast(0L)
        repository.awaitingFullStream = sameTrack && clamped == 0L &&
            (streamBaseOffsetMs > 0L || repository.awaitingFullStream)
        streamBaseOffsetMs = clamped
        repository.setStreamBaseOffsetMs(clamped)
    }

    private fun clearStreamBaseOffset(trackId: String? = null) {
        if (trackId != null) {
            dataSourceFactory?.clearTimeOffsetOverride(trackId)
        } else {
            dataSourceFactory?.clearAllTimeOffsetOverrides()
        }
        setStreamBaseOffset(0L, sameTrack = trackId != null)
    }

    private fun clampStreamPositionMs(targetMs: Long, durationMs: Long): Long =
        if (durationMs > 1_000L) targetMs.coerceIn(0L, durationMs - 1_000L) else targetMs.coerceAtLeast(0L)

    // Stop and fatal errors release the period but keep its relative playhead. Stage the
    // absolute time for the next prepare without starting playback or losing a later seek.
    private fun stageIdleStreamPosition(active: Player, targetMs: Long): Boolean {
        if (isReloadingForTimeOffset || (streamBaseOffsetMs == 0L && !repository.awaitingFullStream)) return false
        val trackId = active.currentMediaItem?.let { AutoBrowseTree.resolveTrackId(it) } ?: return false
        val factory = dataSourceFactory ?: return false
        val position = clampStreamPositionMs(targetMs, repository.effectiveDurationMs(active.duration))
        val relativeMs = position - streamBaseOffsetMs
        if (relativeMs >= 0L && factory.reopenBufferedStream(trackId, streamBaseOffsetMs, allowPartial = true)) {
            restoredStreamPositionMs = position.takeIf { relativeMs >= 1_000L }
            if (relativeMs != active.currentPosition) active.seekTo(active.currentMediaItemIndex, relativeMs)
            return true
        }
        val startSecs = (position / 1_000L).toInt()
        factory.setTimeOffsetOverride(trackId, startSecs)
        setStreamBaseOffset(startSecs * 1_000L)
        active.seekTo(active.currentMediaItemIndex, position % 1_000L)
        return true
    }

    // A cached server response can be seekable but still start at the requested offset.
    // Only a switch to the full local file needs an additional absolute seek.
    private fun seekPromotedLocalFile(trackId: String) {
        val currentPlayer = player ?: return
        if (streamBaseOffsetMs <= 0L || dataSourceFactory?.isPinnedLocalFile(trackId) != true) return
        val item = currentPlayer.currentMediaItem ?: return
        if (AutoBrowseTree.resolveTrackId(item) != trackId) return

        val targetMs = effectivePositionMs(currentPlayer)
        clearStreamBaseOffset(trackId)
        val curIdx = currentPlayer.currentMediaItemIndex
        if (curIdx != C.INDEX_UNSET) {
            currentPlayer.seekTo(curIdx, targetMs)
        }

        val durMs = repository.effectiveDurationMs(currentPlayer.duration)
        lastActivePositionMs = targetMs
        if (durMs > 0L) lastActiveTrackDurationMs = durMs
        repository.updatePlaybackStatus(
            isPlaying = currentPlayer.isPlaying,
            isBuffering = true,
            positionMs = targetMs,
            durationMs = durMs,
            bufferedPositionMs = targetMs,
            isSeekPending = true,
            isCurrentItemSeekable = true,
            playWhenReady = currentPlayer.playWhenReady,
        )
    }

    private fun effectivePositionMs(currentPlayer: Player): Long =
        (currentPlayer.currentPosition.coerceAtLeast(0L) + streamBaseOffsetMs).coerceAtLeast(0L)

    private fun effectiveBufferedPositionMs(currentPlayer: Player): Long =
        (currentPlayer.bufferedPosition.coerceAtLeast(0L) + streamBaseOffsetMs).coerceAtLeast(0L)

    // Media3 discards the initial position on an unseekable stream. Wait for the real seek map.
    internal fun takeStreamResumePosition(window: Timeline.Window, streaming: Boolean): Long? {
        if (window.isPlaceholder) return null
        val target = restoredStreamPositionMs
        restoredStreamPositionMs = null
        return target?.takeIf { streaming && !window.isSeekable }
    }

    internal fun seekStreamAt(
        currentPlayer: Player,
        rawTargetMs: Long,
        requestedTrack: String?,
        fromRestore: Boolean = false,
    ): SessionResult {
        val curIdx = currentPlayer.currentMediaItemIndex
        val currentItem = currentPlayer.currentMediaItem
        if (curIdx == C.INDEX_UNSET || curIdx !in 0 until currentPlayer.mediaItemCount || currentItem == null) {
            return SessionResult(SessionError.ERROR_INVALID_STATE)
        }
        val trackId = AutoBrowseTree.resolveTrackId(currentItem)
        if (trackId.isBlank()) {
            return SessionResult(SessionError.ERROR_BAD_VALUE)
        }
        if (requestedTrack != null && requestedTrack != trackId) {
            return SessionResult(SessionError.ERROR_INVALID_STATE)
        }
        if (sessionPlayer.lostSource || player is OutputPlayer) {
            sessionPlayer.seekTo(curIdx, rawTargetMs)
            return SessionResult(SessionResult.RESULT_SUCCESS)
        }
        restoredStreamPositionMs = null
        val durMs = currentItem.mediaMetadata.durationMs
            ?.takeIf { it > 0L }
            ?: repository.effectiveDurationMs(currentPlayer.duration)
        val clampedMs = clampStreamPositionMs(rawTargetMs, durMs)
        val relativeMs = clampedMs - streamBaseOffsetMs
        if (relativeMs >= 0L && currentPlayer.isCurrentMediaItemSeekable &&
            currentPlayer.playbackState == Player.STATE_READY &&
            dataSourceFactory?.canSeekInPlace(
                trackId, relativeMs, currentPlayer.currentPosition, currentPlayer.bufferedPosition, BACK_BUFFER_DURATION_MS,
            ) != false
        ) {
            // A timeOffset response starts partway through the song. Keep Media3's
            // decoder and buffered samples, expressing the target relative to that start.
            currentPlayer.seekTo(curIdx, relativeMs)
            return SessionResult(SessionResult.RESULT_SUCCESS)
        }

        val reuse = relativeMs >= 0L &&
            dataSourceFactory?.reopenBufferedStream(trackId, streamBaseOffsetMs) == true
        reopenStreamAt(currentPlayer, trackId, clampedMs, durMs, reuse, isSeek = !fromRestore)
        return SessionResult(SessionResult.RESULT_SUCCESS)
    }

    /** Loads the current song again from [positionMs] on, or from the buffer if [reuse]. */
    private fun reopenStreamAt(
        currentPlayer: Player,
        trackId: String,
        positionMs: Long,
        durationMs: Long,
        reuse: Boolean,
        isSeek: Boolean,
    ) {
        val curIdx = currentPlayer.currentMediaItemIndex
        val targetSecs = (positionMs / 1_000L).toInt()
        val newBaseMs = if (reuse) streamBaseOffsetMs else targetSecs * 1_000L
        val startMs = if (reuse) positionMs - streamBaseOffsetMs else 0L

        val wasPlayWhenReady = currentPlayer.playWhenReady
        isReloadingForTimeOffset = true
        try {
            if (!reuse) {
                setStreamBaseOffset(newBaseMs)
                dataSourceFactory?.setTimeOffsetOverride(trackId, targetSecs)
            }
            // The old extractor has no seek map. Recreate it over the completed bytes if
            // available, or request the missing part of the song at the selected second.
            currentPlayer.stop()
            currentPlayer.seekTo(curIdx, startMs)
            currentPlayer.prepare()
            currentPlayer.playWhenReady = wasPlayWhenReady
        } finally {
            isReloadingForTimeOffset = false
        }

        lastActivePositionMs = newBaseMs + startMs
        repository.updatePlaybackStatus(
            isPlaying = currentPlayer.isPlaying,
            isBuffering = true,
            positionMs = lastActivePositionMs,
            durationMs = durationMs,
            bufferedPositionMs = lastActivePositionMs,
            isSeekPending = isSeek,
            isCurrentItemSeekable = currentPlayer.isCurrentMediaItemSeekable,
            playWhenReady = wasPlayWhenReady,
        )
    }

    /**
     * A song this device cannot read goes on in a format that the server makes. An error alone may
     * pass, so only a song with [noDecoder] is asked for that way again and gets another copy.
     */
    private fun playConverted(currentPlayer: Player, noDecoder: Boolean): Boolean {
        val item = currentPlayer.currentMediaItem ?: return false
        val trackId = AutoBrowseTree.resolveTrackId(item)
        val core = coreOrNull() ?: return false
        if (offlinePlayback(currentPlayer) || core.isOfflineOnly()) return false
        if (dataSourceFactory?.convert(trackId, noDecoder) != true) return false
        val position = restoredStreamPositionMs ?: effectivePositionMs(currentPlayer)
        restoredStreamPositionMs = null
        val durationMs = repository.effectiveDurationMs(currentPlayer.duration)
        reopenStreamAt(currentPlayer, trackId, position, durationMs, reuse = false, isSeek = false)
        return true
    }

    /** Each play of a song whose saved copy has no decoder here asks for another copy, until there is one. */
    private fun replaceCopy(trackId: String, profile: FfiAudioQualityProfile) {
        val core = coreOrNull() ?: return
        if (!repository.playbackState.value.isUnmeteredNetwork || !copiesBeingReplaced.add(trackId)) return
        serviceScope.launch(Dispatchers.IO) {
            try {
                core.downloadTrack(trackId, profile, pinned = false, pinSource = null)
                dataSourceFactory?.copyReplaced(trackId)
            } catch (_: FfiException) {
                // The next time it plays asks again.
            } finally {
                copiesBeingReplaced.remove(trackId)
            }
        }
    }

    private fun leaveSilentSong(currentPlayer: Player) {
        // Play loads it again then, instead of going on with silence.
        sessionPlayer.stopSilent()
        val core = coreOrNull()
        if (core != null && currentPlayer.playWhenReady && offlinePlayback(currentPlayer)) {
            skipToNextCachedTrack(currentPlayer, core, PlaybackFailure.LOAD, R.string.player_skipped_broken)
        } else {
            failPlayback(currentPlayer, PlaybackFailure.LOAD)
        }
    }

    private fun dispatchScrobbleEvent(event: ScrobbleEvent) {
        val activeCtx = currentTrackContext
        val core = coreOrNull() ?: return
        val preview = event.preview
        if (preview == null && activeCtx?.trackId == event.songId && activeCtx.isPendingDiscovery) return
        val checkpoint = captureSessionSnapshot(player)?.takeIf {
            it.activePlay?.songId == it.queueTrackIds.getOrNull(it.currentIndex)
        }?.let { PlaybackSessionStore.enqueueSave(core, it) }
        serviceScope.launch(Dispatchers.IO) {
            checkpoint?.join()
            runCatching {
                if (preview != null) {
                    if (core.enqueueDiscoveryPlay(preview)) DiscoveryPlayWorker.schedule(applicationContext)
                } else {
                    core.enqueueMutation(event.toOutboxMutation())
                    SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(applicationContext)
                }
            }
        }
    }

    private fun prefetchCoverArtAsync(
        core: CoreClient,
        coverArtIds: Collection<String>,
        notifyParentId: String? = null,
        notifyItemCount: Int = 0,
        notifyParams: LibraryParams? = null,
    ) {
        if (core.isOfflineOnly()) return
        val uniqueIds = coverArtIds
            .asSequence()
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .distinct()
            .toList()
        if (uniqueIds.isEmpty()) return

        val parentKey = notifyParentId?.takeIf { it.isNotBlank() }
        if (parentKey != null && !activePrefetchParents.add(parentKey)) {
            return
        }

        serviceScope.launch(Dispatchers.IO) {
            try {
                val toFetch = uniqueIds
                    .filter { artId ->
                        if (CoverArtContentProvider.isNegativelyCached(artId)) {
                            return@filter false
                        }
                        val alreadyLocal = try {
                            core.coverArtLocalPathSync(artId)
                        } catch (e: CancellationException) {
                            throw e
                        } catch (_: Exception) {
                            null
                        }
                        alreadyLocal.isNullOrBlank()
                    }
                    .take(MAX_COVER_ART_PREFETCH_BATCH)

                val prefetchSemaphore = Semaphore(COVER_ART_PREFETCH_CONCURRENCY)
                val newlyFetched = coroutineScope {
                    toFetch.map { artId ->
                        async {
                            prefetchSemaphore.withPermit {
                                if (!isActive ||
                                    core.isOfflineOnly() ||
                                    CoverArtContentProvider.isNegativelyCached(artId)
                                ) {
                                    return@withPermit false
                                }
                                val fetchedPath = try {
                                    core.getOrFetchCoverArt(artId, COVER_ART_PREFETCH_SIZE_PX)
                                } catch (e: CancellationException) {
                                    throw e
                                } catch (_: FfiException.InvalidInput) {
                                    CoverArtContentProvider.recordNegativeCache(artId)
                                    return@withPermit false
                                } catch (e: FfiException.Subsonic) {
                                    if (e.code == CoverArtContentProvider.SUBSONIC_ERR_DATA_NOT_FOUND) {
                                        CoverArtContentProvider.recordNegativeCache(artId)
                                    }
                                    return@withPermit false
                                } catch (e: FfiException.ServerHttp) {
                                    val code = e.status.toInt()
                                    if (code == 404 || code == 410) {
                                        CoverArtContentProvider.recordNegativeCache(artId)
                                    }
                                    return@withPermit false
                                } catch (_: Exception) {
                                    return@withPermit false
                                }
                                if (fetchedPath.isNullOrBlank()) {
                                    CoverArtContentProvider.recordNegativeCache(artId)
                                    return@withPermit false
                                }
                                val file = File(fetchedPath)
                                if (!file.exists() || !file.isFile) {
                                    return@withPermit false
                                }
                                if (NavidromePlaceholderDetector.isPlaceholder(file)) {
                                    CoverArtContentProvider.recordNegativeCache(artId)
                                    return@withPermit false
                                }
                                CoverArtContentProvider.clearNegativeCache(artId)
                                true
                            }
                        }
                    }.awaitAll().count { it }
                }

                if (newlyFetched > 0 && parentKey != null) {
                    val nowMs = System.currentTimeMillis()
                    val lastMs = lastNotifyChangedByParentMs[parentKey] ?: 0L
                    if (nowMs - lastMs >= PREFETCH_NOTIFY_COOLDOWN_MS) {
                        lastNotifyChangedByParentMs[parentKey] = nowMs
                        withContext(Dispatchers.Main.immediate) {
                            mediaLibrarySession?.notifyChildrenChanged(
                                parentKey,
                                notifyItemCount,
                                notifyParams,
                            )
                        }
                    }
                }
            } finally {
                if (parentKey != null) {
                    activePrefetchParents.remove(parentKey)
                }
            }
        }
    }

    private fun offlinePlayback(active: Player?): Boolean =
        repository.playbackState.value.offlineOnly ||
            active?.currentMediaItem?.mediaMetadata?.extras?.getBoolean(AutoBrowseTree.EXTRA_OFFLINE_ONLY) == true

    private fun refreshActiveMetadata(context: TrackActionContext) {
        val active = player ?: return
        val item = active.currentMediaItem ?: return
        val updated = AutoCustomActions.withTrackContext(item, context)
        if (updated !== item) active.replaceMediaItem(active.currentMediaItemIndex, updated)
    }

    /** The repository holds the state of the song for every surface, whoever changed it. */
    private fun followShownSong(shown: TrackActionContext?) {
        val known = currentTrackContext ?: return
        if (shown == null || shown.trackId != known.trackId || shown.sameControls(known)) return
        if (known.isPendingDiscovery) {
            // It began as a preview and stays one.
            confirmPreview(known.trackId, known.discoveryTrackId)
            repository.updatePlay(scrobbleTracker.snapshot())
        }
        val updated = if (shown.isPendingDiscovery || shown.isSeasonal) {
            shown.copy(discoveryTrackId = known.discoveryTrackId)
        } else shown
        currentTrackContext = updated
        refreshActiveMetadata(updated)
        publishControllerCustomLayouts(updated, repository.playbackState.value.librarySecondaryAction)
    }

    private fun refreshControllerCommands(session: MediaSession, controller: MediaSession.ControllerInfo) {
        session.setAvailableCommands(
            controller,
            controllerCommands(controller),
            MediaSession.ConnectionResult.DEFAULT_PLAYER_COMMANDS,
        )
    }

    private fun controllerCommands(controller: MediaSession.ControllerInfo): SessionCommands =
        MediaSession.ConnectionResult.DEFAULT_SESSION_AND_LIBRARY_COMMANDS.buildUpon().apply {
            // Legacy browsers derive SEARCH_SUPPORTED from commands, ignoring the root extras.
            if (!AutoLibraryState.supportsSearch()) remove(SessionCommand.COMMAND_CODE_LIBRARY_SEARCH)
            for (button in trackButtons.layout) button.sessionCommand?.let { add(it) }
            if (controller.packageName == packageName) {
                add(SessionCommand(ACTION_RESTORE_PHONE_QUEUE, Bundle.EMPTY))
                for (command in AutoCustomActions.PHONE_COMMANDS) add(command)
            }
            for (command in AutoCustomActions.QUEUE_AND_TIMER_COMMANDS) add(command)
            add(SessionCommand(ACTION_SEEK_NON_SEEKABLE_STREAM, Bundle.EMPTY))
        }.build()

    private fun publishControllerCustomLayouts(
        trackContext: TrackActionContext?,
        secondaryAction: LibrarySecondaryAction,
        forceRefresh: Boolean = false,
    ) {
        // The listener sees the song of another device then, and this one is paused.
        val shown = trackContext?.takeUnless {
            repository.playbackState.value.isRemoteControlling || it.trackId in repository.goneSongIds.value
        }
        // A catalog refresh can supply a discovery row ID without changing a single button.
        // Keep the existing binding in that case, including any action already in flight.
        val allowRadio = !offlinePlayback(player)
        val localeTag = LocalizedContext.readSavedLocaleTag(this)
        if (!forceRefresh && trackButtons.generation == trackContextGeneration &&
            trackButtons.secondary == secondaryAction &&
            trackButtons.allowRadio == allowRadio &&
            trackButtons.localeTag == localeTag &&
            trackButtons.context?.sameControls(shown) == true
        ) return
        trackButtons.retire()
        val localizedCtx = LocalizedContext.wrap(this, localeTag)
        trackButtons = TrackActionBindings(
            context = shown,
            secondary = secondaryAction,
            generation = trackContextGeneration,
            allowRadio = allowRadio,
            resourceContext = localizedCtx,
            localeTag = localeTag,
        )
        val session = mediaLibrarySession ?: return
        val controllers = session.connectedControllers
        for (controller in controllers) {
            refreshControllerCommands(session, controller)
        }
        session.setCustomLayout(trackButtons.layout)
        // The targeted notification update also republishes framework playback controls.
        controllers.firstOrNull { session.isMediaNotificationController(it) }?.let {
            session.setCustomLayout(it, trackButtons.layout)
        }
    }

    private fun isSleepTimerCustomAction(action: String): Boolean =
        action == AutoCustomActions.ACTION_SET_SLEEP_TIMER ||
            action == AutoCustomActions.ACTION_EXTEND_SLEEP_TIMER ||
            action == AutoCustomActions.ACTION_CANCEL_SLEEP_TIMER

    private fun handleSleepTimerCustomCommand(
        action: String,
        args: Bundle,
        commandExtras: Bundle,
    ): SessionResult {
        val controller = sleepTimerController ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        val mergedEndOfTrack = args.getBoolean(
            AutoCustomActions.EXTRA_SLEEP_END_OF_TRACK,
            commandExtras.getBoolean(AutoCustomActions.EXTRA_SLEEP_END_OF_TRACK, false),
        )
        val mergedMinutes = when {
            args.containsKey(AutoCustomActions.EXTRA_SLEEP_MINUTES) ->
                args.getInt(AutoCustomActions.EXTRA_SLEEP_MINUTES, 0)
            commandExtras.containsKey(AutoCustomActions.EXTRA_SLEEP_MINUTES) ->
                commandExtras.getInt(AutoCustomActions.EXTRA_SLEEP_MINUTES, 0)
            else -> 0
        }
        return when (action) {
            AutoCustomActions.ACTION_SET_SLEEP_TIMER -> {
                if (mergedEndOfTrack) {
                    controller.startEndOfTrack()
                    SessionResult(SessionResult.RESULT_SUCCESS)
                } else if (mergedMinutes > 0) {
                    controller.startDuration(mergedMinutes)
                    SessionResult(SessionResult.RESULT_SUCCESS)
                } else {
                    SessionResult(SessionError.ERROR_BAD_VALUE)
                }
            }

            AutoCustomActions.ACTION_EXTEND_SLEEP_TIMER -> {
                val delta = if (mergedMinutes > 0) mergedMinutes else 5
                controller.extend(delta)
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_CANCEL_SLEEP_TIMER -> {
                controller.cancel()
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            else -> SessionResult(SessionError.ERROR_NOT_SUPPORTED)
        }
    }

    /**
     * Every press on a headset, the lock screen, the notification, the widget or in the car. Endless,
     * a call and the skip of a song that needs a connection act on the player itself, not here.
     */
    private fun choosesMusic(playerCommand: Int): Boolean = when (playerCommand) {
        Player.COMMAND_PLAY_PAUSE,
        Player.COMMAND_STOP,
        Player.COMMAND_SEEK_TO_NEXT,
        Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
        Player.COMMAND_SEEK_TO_PREVIOUS,
        Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
        Player.COMMAND_SEEK_TO_MEDIA_ITEM,
        Player.COMMAND_SET_MEDIA_ITEM,
        Player.COMMAND_CHANGE_MEDIA_ITEMS,
        -> true
        else -> false
    }

    private fun isQueueCustomAction(action: String): Boolean =
        action == AutoCustomActions.ACTION_MOVE_QUEUE_ITEM ||
            action == AutoCustomActions.ACTION_ENQUEUE_NEXT ||
            action == AutoCustomActions.ACTION_ENQUEUE_LAST ||
            action == AutoCustomActions.ACTION_REPLACE_UPCOMING

    private fun handlePreparePinnedShuffle(
        args: Bundle,
        commandExtras: Bundle,
    ): SessionResult {
        val expectedCount = when {
            args.containsKey(AutoCustomActions.EXTRA_EXPECTED_COUNT) ->
                args.getInt(AutoCustomActions.EXTRA_EXPECTED_COUNT, 0)
            commandExtras.containsKey(AutoCustomActions.EXTRA_EXPECTED_COUNT) ->
                commandExtras.getInt(AutoCustomActions.EXTRA_EXPECTED_COUNT, 0)
            else -> 0
        }
        if (expectedCount <= 0) {
            return SessionResult(SessionError.ERROR_BAD_VALUE)
        }
        val startIndex = when {
            args.containsKey(AutoCustomActions.EXTRA_START_INDEX) ->
                args.getInt(AutoCustomActions.EXTRA_START_INDEX, 0)
            commandExtras.containsKey(AutoCustomActions.EXTRA_START_INDEX) ->
                commandExtras.getInt(AutoCustomActions.EXTRA_START_INDEX, 0)
            else -> 0
        }.coerceIn(0, expectedCount - 1)
        val gen = queueGeneration.incrementAndGet()
        lastShuffleOrder = null
        pendingPinnedShuffleStart = PendingPinnedShuffle(
            generation = gen,
            startIndex = startIndex,
            expectedItemCount = expectedCount,
        )
        return SessionResult(SessionResult.RESULT_SUCCESS)
    }

    private fun isEndlessCustomAction(action: String): Boolean =
        action == AutoCustomActions.ACTION_SET_ENDLESS ||
            action == AutoCustomActions.ACTION_SET_ENDLESS_FEEL ||
            action == AutoCustomActions.ACTION_REFRESH_ENDLESS ||
            action == AutoCustomActions.ACTION_PROMOTE_ENDLESS_ITEM

    private fun collectEndlessRawIndices(currentPlayer: Player): Set<Int> {
        val count = currentPlayer.mediaItemCount
        if (count <= 0) return emptySet()
        val result = HashSet<Int>()
        for (i in 0 until count) {
            if (AutoBrowseTree.isEndlessFromExtras(currentPlayer.getMediaItemAt(i).mediaMetadata.extras)) {
                result.add(i)
            }
        }
        return result
    }

    private data class RestoredShuffle(
        val generation: Long,
        val ids: List<String>,
        val order: List<Int>,
    )

    // Media3 installs the returned items after the callback completes. A shuffle order set
    // earlier would be discarded when ExoPlayer replaces the playlist.
    private fun prepareRestoredShuffle(items: List<MediaItem>, order: List<Int>) {
        pendingPinnedShuffleStart = null
        pendingRestoredShuffle = RestoredShuffle(
            queueGeneration.get(),
            items.map { AutoBrowseTree.resolveTrackId(it) },
            order,
        )
    }

    private fun applyRestoredShuffle(currentPlayer: Player) {
        val pending = pendingRestoredShuffle ?: return
        pendingRestoredShuffle = null
        if (pending.generation != queueGeneration.get() ||
            pending.ids.size != currentPlayer.mediaItemCount ||
            pending.ids != extractQueueTrackIds(currentPlayer)
        ) return
        lastShuffleOrder = null
        if (pending.order.isEmpty()) {
            currentPlayer.shuffleModeEnabled = false
            return
        }
        applyCustomShuffleOrder(currentPlayer, pending.order.toIntArray())
        if (!currentPlayer.shuffleModeEnabled) {
            // ExoPlayer may dispatch this change after the current timeline callback returns.
            enablingRestoredShuffle = true
            currentPlayer.shuffleModeEnabled = true
        }
    }

    private fun applyCustomShuffleOrder(currentPlayer: Player, order: IntArray) {
        lastShuffleOrder = order
        isApplyingCustomShuffleOrder = true
        try {
            if (currentPlayer === player) local.setShuffleOrder(DefaultShuffleOrder(order, Random.nextLong()))
        } finally {
            isApplyingCustomShuffleOrder = false
        }
    }

    @Suppress("DEPRECATION")
    private fun extractMediaItemsFromBundle(args: Bundle, commandExtras: Bundle): List<MediaItem> {
        val bundles: ArrayList<Bundle>? = when {
            args.containsKey(AutoCustomActions.EXTRA_MEDIA_ITEMS) ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    args.getParcelableArrayList(AutoCustomActions.EXTRA_MEDIA_ITEMS, Bundle::class.java)
                } else {
                    args.getParcelableArrayList(AutoCustomActions.EXTRA_MEDIA_ITEMS)
                }
            commandExtras.containsKey(AutoCustomActions.EXTRA_MEDIA_ITEMS) ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    commandExtras.getParcelableArrayList(AutoCustomActions.EXTRA_MEDIA_ITEMS, Bundle::class.java)
                } else {
                    commandExtras.getParcelableArrayList(AutoCustomActions.EXTRA_MEDIA_ITEMS)
                }
            else -> null
        }
        if (bundles.isNullOrEmpty()) return emptyList()
        return bundles.mapNotNull { bundle ->
            runCatching { MediaItem.fromBundle(bundle) }.getOrNull()
        }
    }

    private suspend fun resolveBundledItems(
        items: List<MediaItem>,
        core: CoreClient?,
    ): List<MediaItem> {
        if (items.isEmpty()) return emptyList()
        if (core != null && items.any { it.localConfiguration == null }) {
            return withContext(Dispatchers.IO) {
                MediaLibraryResolver.hydrateMediaItems(core, items, artAuthority)
            }
        }
        return items
    }

    private fun replaceUpcomingItemsOnPlayer(
        currentPlayer: Player,
        newItems: List<MediaItem>,
    ) {
        val curIdx = currentPlayer.currentMediaItemIndex
        val hasActiveTrack = currentPlayer.mediaItemCount > 0 && curIdx in 0 until currentPlayer.mediaItemCount
        val activeTrackId = if (hasActiveTrack) {
            currentPlayer.currentMediaItem?.let { AutoBrowseTree.resolveTrackId(it) }
        } else {
            null
        }
        val filteredItems = deduplicateUpcomingItems(newItems, activeTrackId)
        if (filteredItems.isEmpty()) return

        if (!hasActiveTrack) {
            currentPlayer.setMediaItems(filteredItems, 0, 0L)
            if (currentPlayer.shuffleModeEnabled) {
                applyCustomShuffleOrder(currentPlayer, IntArray(filteredItems.size) { it })
            }
            currentPlayer.prepare()
            currentPlayer.play()
            return
        }

        if (!currentPlayer.shuffleModeEnabled) {
            val nextStart = curIdx + 1
            if (nextStart < currentPlayer.mediaItemCount) {
                currentPlayer.removeMediaItems(nextStart, currentPlayer.mediaItemCount)
            }
            currentPlayer.addMediaItems(nextStart, filteredItems)
            return
        }

        val oldOrder = ShuffleOrderHelper.extractShuffleOrder(currentPlayer)
        val upcomingDesc = ShuffleOrderHelper.collectUpcomingIndicesDescending(oldOrder, curIdx)
        for (idx in upcomingDesc) {
            if (idx in 0 until currentPlayer.mediaItemCount) {
                currentPlayer.removeMediaItem(idx)
            }
        }
        val insertStart = currentPlayer.mediaItemCount
        currentPlayer.addMediaItems(filteredItems)
        val newOrder = ShuffleOrderHelper.replaceUpcomingInShuffleOrder(
            oldOrder = oldOrder,
            currentRawIndex = curIdx,
            newItemsRawStart = insertStart,
            newItemsCount = filteredItems.size,
        )
        applyCustomShuffleOrder(currentPlayer, newOrder)
    }

    private suspend fun handleQueueCustomCommand(
        action: String,
        args: Bundle,
        commandExtras: Bundle,
        core: CoreClient?,
        request: Long,
    ): SessionResult {
        val currentPlayer = player ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        return when (action) {
            AutoCustomActions.ACTION_MOVE_QUEUE_ITEM -> {
                val fromIndex = when {
                    args.containsKey(AutoCustomActions.EXTRA_FROM_INDEX) ->
                        args.getInt(AutoCustomActions.EXTRA_FROM_INDEX, -1)
                    commandExtras.containsKey(AutoCustomActions.EXTRA_FROM_INDEX) ->
                        commandExtras.getInt(AutoCustomActions.EXTRA_FROM_INDEX, -1)
                    else -> -1
                }
                val toIndex = when {
                    args.containsKey(AutoCustomActions.EXTRA_TO_INDEX) ->
                        args.getInt(AutoCustomActions.EXTRA_TO_INDEX, -1)
                    commandExtras.containsKey(AutoCustomActions.EXTRA_TO_INDEX) ->
                        commandExtras.getInt(AutoCustomActions.EXTRA_TO_INDEX, -1)
                    else -> -1
                }
                val count = currentPlayer.mediaItemCount
                if (fromIndex !in 0 until count || toIndex !in 0 until count) {
                    return SessionResult(SessionError.ERROR_BAD_VALUE)
                }
                if (fromIndex == toIndex) {
                    return SessionResult(SessionResult.RESULT_SUCCESS)
                }

                isMutatingEndlessTail = true
                try {
                    if (!currentPlayer.shuffleModeEnabled) {
                        val curIdx = currentPlayer.currentMediaItemIndex
                        val movingIsEndless = AutoBrowseTree.isEndlessFromExtras(
                            currentPlayer.getMediaItemAt(fromIndex).mediaMetadata.extras,
                        )
                        val targetIsEndless = AutoBrowseTree.isEndlessFromExtras(
                            currentPlayer.getMediaItemAt(toIndex).mediaMetadata.extras,
                        )
                        val shouldPromote = movingIsEndless && (toIndex <= curIdx || !targetIsEndless)
                        currentPlayer.moveMediaItem(fromIndex, toIndex)
                        if (shouldPromote && toIndex in 0 until currentPlayer.mediaItemCount) {
                            val promoted = AutoBrowseTree.withEndlessFlag(
                                currentPlayer.getMediaItemAt(toIndex),
                                isEndless = false,
                                reasonLabel = null,
                            )
                            currentPlayer.replaceMediaItem(toIndex, promoted)
                        }
                    } else {
                        val oldOrder = ShuffleOrderHelper.extractShuffleOrder(currentPlayer)
                        if (fromIndex !in oldOrder.indices || toIndex !in oldOrder.indices) {
                            return SessionResult(SessionError.ERROR_BAD_VALUE)
                        }
                        val movingRaw = oldOrder[fromIndex]
                        val targetRaw = oldOrder[toIndex]
                        val curShufflePos = oldOrder.indexOf(currentPlayer.currentMediaItemIndex)
                        val movingIsEndless = AutoBrowseTree.isEndlessFromExtras(
                            currentPlayer.getMediaItemAt(movingRaw).mediaMetadata.extras,
                        )
                        val targetIsEndless = AutoBrowseTree.isEndlessFromExtras(
                            currentPlayer.getMediaItemAt(targetRaw).mediaMetadata.extras,
                        )
                        val shouldPromote = movingIsEndless && (toIndex <= curShufflePos || !targetIsEndless)
                        if (shouldPromote) {
                            val promoted = AutoBrowseTree.withEndlessFlag(
                                currentPlayer.getMediaItemAt(movingRaw),
                                isEndless = false,
                                reasonLabel = null,
                            )
                            currentPlayer.replaceMediaItem(movingRaw, promoted)
                        }
                        val newOrder = ShuffleOrderHelper.moveInShuffleOrder(oldOrder, fromIndex, toIndex)
                        applyCustomShuffleOrder(currentPlayer, newOrder)
                    }
                    syncRepositoryQueueFromPlayer(currentPlayer)
                } finally {
                    isMutatingEndlessTail = false
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_ENQUEUE_NEXT -> {
                val items = resolveBundledItems(extractMediaItemsFromBundle(args, commandExtras), core)
                if (!transportIntent.isQueueCurrent(request)) return SessionResult(SessionError.ERROR_INVALID_STATE)
                if (items.isEmpty()) return SessionResult(SessionError.ERROR_BAD_VALUE)
                isMutatingEndlessTail = true
                try {
                    enqueueNextOnPlayer(currentPlayer, items) { order ->
                        applyCustomShuffleOrder(currentPlayer, order)
                    }
                    syncRepositoryQueueFromPlayer(currentPlayer)
                } finally {
                    isMutatingEndlessTail = false
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_ENQUEUE_LAST -> {
                val items = resolveBundledItems(extractMediaItemsFromBundle(args, commandExtras), core)
                if (!transportIntent.isQueueCurrent(request)) return SessionResult(SessionError.ERROR_INVALID_STATE)
                if (items.isEmpty()) return SessionResult(SessionError.ERROR_BAD_VALUE)
                isMutatingEndlessTail = true
                try {
                    enqueueLastOnPlayer(currentPlayer, items) { order ->
                        applyCustomShuffleOrder(currentPlayer, order)
                    }
                    syncRepositoryQueueFromPlayer(currentPlayer)
                } finally {
                    isMutatingEndlessTail = false
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_REPLACE_UPCOMING -> {
                val items = resolveBundledItems(extractMediaItemsFromBundle(args, commandExtras), core)
                if (!transportIntent.isCurrent(request)) return SessionResult(SessionError.ERROR_INVALID_STATE)
                if (items.isEmpty()) return SessionResult(SessionError.ERROR_BAD_VALUE)
                queueGeneration.incrementAndGet()
                cancelEndlessJob()
                pendingAutoResumeOnEndlessAppend = false
                consecutiveEndlessFailures = 0
                lastEndlessFailureMs = 0L
                currentTrackIsAlbumContext = false
                updateReplayGainTarget(currentPlayer)

                isMutatingEndlessTail = true
                try {
                    replaceUpcomingItemsOnPlayer(currentPlayer, items)
                    behindPicks.forget()
                    syncRepositoryQueueFromPlayer(currentPlayer)
                } finally {
                    isMutatingEndlessTail = false
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            else -> SessionResult(SessionError.ERROR_NOT_SUPPORTED)
        }
    }

    private fun isQueueCutAction(action: String): Boolean =
        action == AutoCustomActions.ACTION_CUT_QUEUE ||
            action == AutoCustomActions.ACTION_RESTORE_QUEUE_CUT ||
            action == AutoCustomActions.ACTION_FORGET_QUEUE_CUT

    private fun dropQueueCuts() {
        queueCuts.clear()
        repository.updateQueueCuts(emptySet())
    }

    private fun handleQueueCutCommand(action: String, args: Bundle): SessionResult {
        val currentPlayer = player ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        // Songs that are taken out without a key do not come back.
        val key = args.getString(AutoCustomActions.EXTRA_CUT_KEY)
        val done = when (action) {
            AutoCustomActions.ACTION_CUT_QUEUE -> cutQueue(currentPlayer, key, QueuePick.from(args))
            AutoCustomActions.ACTION_RESTORE_QUEUE_CUT -> key != null && restoreQueueCut(currentPlayer, key)
            else -> {
                key?.let(queueCuts::forget)
                true
            }
        }
        repository.updateQueueCuts(queueCuts.keys)
        maybeTriggerEndlessRefill(
            currentPlayer = currentPlayer,
            autoResumeIfEnded = currentPlayer.playbackState == Player.STATE_ENDED && currentPlayer.playWhenReady,
        )
        return SessionResult(if (done) SessionResult.RESULT_SUCCESS else SessionError.ERROR_INVALID_STATE)
    }

    private fun restoreQueueCut(currentPlayer: Player, key: String): Boolean {
        val behind = queueCuts.behind(key)
        val restored = changeQueue(currentPlayer) {
            queueCuts.restore(currentPlayer, key, endlessEnabled) { order ->
                applyCustomShuffleOrder(currentPlayer, order)
            }
        }
        if (!restored) return false
        behind?.let(behindPicks::putBack)
        behindPicks.isOver = false
        return true
    }

    private fun cutQueue(currentPlayer: Player, key: String?, pick: QueuePick): Boolean {
        val leaving = QueueCutter.indicesOf(currentPlayer, pick)
        val isLastOne = currentPlayer.currentMediaItemIndex in leaving &&
            QueueBehindPicks.isLast(currentPlayer, leaving)
        val behind = behindPicks.kept.takeIf { pick == QueuePick.UpNext }
        if (!changeQueue(currentPlayer) { queueCuts.cut(currentPlayer, key, pick, behind) }) return false
        if (pick == QueuePick.UpNext) {
            cancelEndlessJob()
            behindPicks.forget()
        }
        if (currentPlayer.mediaItemCount == 0) repository.clearActiveTrack()
        if (isLastOne) endPicks(currentPlayer)
        return true
    }

    /** [next] takes over. The queue from before waits behind New picks, anything else is newer than it. */
    private fun putQueueBehind(next: List<MediaItem>) {
        val currentPlayer = player ?: return
        if (next.isEmpty() || !next.all(AutoBrowseTree::isNewPick)) {
            behindPicks.forget()
        } else if (behindPicks.hold(currentPlayer, effectivePositionMs(currentPlayer))) {
            repository.forgetGoneSongs()
        }
    }

    /** The pick that plays was pressed again. */
    internal fun leavePicks(): SessionResult {
        val currentPlayer = player ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        if (!QueueBehindPicks.playsOnlyPicks(currentPlayer) || !endPicks(currentPlayer)) currentPlayer.pause()
        return SessionResult(SessionResult.RESULT_SUCCESS)
    }

    /** No pick is left to play. True when the queue from before came back. */
    private fun endPicks(currentPlayer: Player): Boolean {
        behindPicks.isOver = behindPicks.isWaiting
        return showQueueBehindPicks(currentPlayer)
    }

    private fun showQueueBehindPicks(currentPlayer: Player): Boolean {
        if (!behindPicks.isOver || behindPicksHasToWait) return false
        val kept = behindPicks.take(repository.goneSongIds.value) ?: return false
        currentPlayer.pause()
        supersedePlayback(queueReplaced = true)
        val generation = queueGeneration.incrementAndGet()
        cancelEndlessJob()
        pendingPinnedShuffleStart = null
        if (kept.order.isNotEmpty()) {
            prepareRestoredShuffle(kept.items, if (currentPlayer.shuffleModeEnabled) kept.order else emptyList())
        } else if (currentPlayer.shuffleModeEnabled) {
            pendingPinnedShuffleStart = PendingPinnedShuffle(generation, kept.index, kept.items.size)
        }
        currentPlayer.setMediaItems(kept.items, kept.index, kept.positionMs)
        currentPlayer.prepare()
        return true
    }

    private fun <T> changeQueue(currentPlayer: Player, change: () -> T): T {
        isMutatingEndlessTail = true
        isCuttingQueue = true
        try {
            return change().also { syncRepositoryQueueFromPlayer(currentPlayer) }
        } finally {
            isMutatingEndlessTail = false
            isCuttingQueue = false
        }
    }

    private suspend fun loadEndlessSettingsFromCore(core: CoreClient) {
        repository.syncEndlessSettings(core, { coreOrNull() === core }, replay = true)
        if (coreOrNull() !== core) return
        val settings = repository.playbackState.value
        endlessEnabled = settings.endlessEnabled
        endlessFeel = parseEndlessFeel(settings.endlessFeel)
        endlessBatchSize = settings.endlessBatchSize
        endlessTriggerRemaining = settings.endlessTriggerRemaining
        endlessIncludeDiscovery = settings.endlessIncludeDiscovery
        endlessSettingsLoaded = true
        val activePlayer = player
        if (activePlayer != null && activePlayer.mediaItemCount > 0) {
            maybeTriggerEndlessRefill(
                currentPlayer = activePlayer,
                autoResumeIfEnded = activePlayer.playbackState == Player.STATE_ENDED,
            )
        }
    }

    private fun persistEndlessSettingsAsync(
        core: CoreClient,
        edit: (FfiEndlessSettings) -> FfiEndlessSettings,
    ) {
        serviceScope.launch {
            repository.syncEndlessSettings(core, { coreOrNull() === core }, edit = edit)
        }
    }

    private fun cancelEndlessJob() {
        endlessJob?.cancel()
        endlessJob = null
        repository.updateEndlessLoading(false)
    }

    private fun stripUnplayedEndlessItems(currentPlayer: Player) {
        queueCuts.onEndlessStripped()
        val indicesToRemove = EndlessQueueHelper.collectUnplayedEndlessIndicesDescending(currentPlayer)
        if (indicesToRemove.isEmpty()) return
        isMutatingEndlessTail = true
        try {
            for (idx in indicesToRemove) {
                if (idx in 0 until currentPlayer.mediaItemCount) {
                    currentPlayer.removeMediaItem(idx)
                }
            }
            syncRepositoryQueueFromPlayer(currentPlayer)
        } finally {
            isMutatingEndlessTail = false
        }
    }

    private fun handleEndlessCustomCommand(
        action: String,
        args: Bundle,
        commandExtras: Bundle,
        core: CoreClient?,
    ): SessionResult {
        val currentPlayer = player
        return when (action) {
            AutoCustomActions.ACTION_SET_ENDLESS -> {
                val enabled = when {
                    args.containsKey(AutoCustomActions.EXTRA_ENABLED) ->
                        args.getBoolean(AutoCustomActions.EXTRA_ENABLED)
                    commandExtras.containsKey(AutoCustomActions.EXTRA_ENABLED) ->
                        commandExtras.getBoolean(AutoCustomActions.EXTRA_ENABLED)
                    else -> !endlessEnabled
                }
                endlessEnabled = enabled
                endlessSettingsLoaded = true
                if (core == null || args.getBoolean(AutoCustomActions.EXTRA_PLAYBACK_ONLY)) {
                    repository.updateEndlessEnabled(enabled)
                } else {
                    persistEndlessSettingsAsync(core) { it.copy(enabled = enabled) }
                }

                if (!enabled) {
                    queueGeneration.incrementAndGet()
                    cancelEndlessJob()
                    pendingAutoResumeOnEndlessAppend = false
                    if (currentPlayer != null) {
                        stripUnplayedEndlessItems(currentPlayer)
                    }
                } else {
                    consecutiveEndlessFailures = 0
                    lastEndlessFailureMs = 0L
                    if (currentPlayer != null) {
                        maybeTriggerEndlessRefill(
                            currentPlayer = currentPlayer,
                            autoResumeIfEnded = currentPlayer.playbackState == Player.STATE_ENDED,
                            forceBypassCooldown = true,
                        )
                    }
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_SET_ENDLESS_FEEL -> {
                val rawFeel = args.getString(AutoCustomActions.EXTRA_FEEL)
                    ?: commandExtras.getString(AutoCustomActions.EXTRA_FEEL)
                val parsedFeel = parseEndlessFeel(rawFeel)
                endlessFeel = parsedFeel
                endlessSettingsLoaded = true
                if (core == null || args.getBoolean(AutoCustomActions.EXTRA_PLAYBACK_ONLY)) {
                    repository.updateEndlessFeel(endlessFeelToKey(parsedFeel))
                } else {
                    persistEndlessSettingsAsync(core) { it.copy(feel = parsedFeel) }
                }

                if (endlessEnabled && currentPlayer != null) {
                    queueGeneration.incrementAndGet()
                    cancelEndlessJob()
                    stripUnplayedEndlessItems(currentPlayer)
                    consecutiveEndlessFailures = 0
                    lastEndlessFailureMs = 0L
                    maybeTriggerEndlessRefill(
                        currentPlayer = currentPlayer,
                        autoResumeIfEnded = currentPlayer.playbackState == Player.STATE_ENDED,
                        forceBypassCooldown = true,
                    )
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_REFRESH_ENDLESS -> {
                if (endlessEnabled && currentPlayer != null) {
                    queueGeneration.incrementAndGet()
                    cancelEndlessJob()
                    stripUnplayedEndlessItems(currentPlayer)
                    consecutiveEndlessFailures = 0
                    lastEndlessFailureMs = 0L
                    maybeTriggerEndlessRefill(
                        currentPlayer = currentPlayer,
                        autoResumeIfEnded = currentPlayer.playbackState == Player.STATE_ENDED,
                        forceBypassCooldown = true,
                    )
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_PROMOTE_ENDLESS_ITEM -> {
                val index = when {
                    args.containsKey(AutoCustomActions.EXTRA_INDEX) ->
                        args.getInt(AutoCustomActions.EXTRA_INDEX, -1)
                    commandExtras.containsKey(AutoCustomActions.EXTRA_INDEX) ->
                        commandExtras.getInt(AutoCustomActions.EXTRA_INDEX, -1)
                    else -> -1
                }
                if (currentPlayer == null || index !in 0 until currentPlayer.mediaItemCount) {
                    return SessionResult(SessionError.ERROR_BAD_VALUE)
                }
                isMutatingEndlessTail = true
                try {
                    val existing = currentPlayer.getMediaItemAt(index)
                    val promoted = AutoBrowseTree.withEndlessFlag(existing, isEndless = false, reasonLabel = null)
                    currentPlayer.replaceMediaItem(index, promoted)
                    val curIdx = currentPlayer.currentMediaItemIndex
                    if (currentPlayer.shuffleModeEnabled) {
                        val oldOrder = ShuffleOrderHelper.extractShuffleOrder(currentPlayer)
                        val newOrder = ShuffleOrderHelper.promoteEndlessInShuffleOrder(
                            oldOrder = oldOrder,
                            rawIndex = index,
                            currentRawIndex = curIdx,
                            isEndlessAtRaw = { rawIdx ->
                                rawIdx in 0 until currentPlayer.mediaItemCount &&
                                    AutoBrowseTree.isEndlessFromExtras(
                                        currentPlayer.getMediaItemAt(rawIdx).mediaMetadata.extras,
                                    )
                            },
                        )
                        if (!newOrder.contentEquals(oldOrder)) {
                            applyCustomShuffleOrder(currentPlayer, newOrder)
                        }
                    } else if (curIdx in 0 until currentPlayer.mediaItemCount && index > curIdx) {
                        val firstEndlessBefore = ((curIdx + 1) until index).firstOrNull { i ->
                            AutoBrowseTree.isEndlessFromExtras(currentPlayer.getMediaItemAt(i).mediaMetadata.extras)
                        }
                        if (firstEndlessBefore != null) {
                            currentPlayer.moveMediaItem(index, firstEndlessBefore)
                        }
                    }
                    syncRepositoryQueueFromPlayer(currentPlayer)
                } finally {
                    isMutatingEndlessTail = false
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            else -> SessionResult(SessionError.ERROR_NOT_SUPPORTED)
        }
    }

    private fun maybeTriggerEndlessRefill(
        currentPlayer: Player,
        autoResumeIfEnded: Boolean,
        forceBypassCooldown: Boolean = false,
    ) {
        if (!endlessEnabled) return
        // Endless would go on after the last pick, and the queue would never come back.
        if (queueCuts.holdsEndless || behindPicks.isWaiting) return
        if (installingPhoneQueue) return
        if (untouchedPhoneQueue != null && !currentPlayer.isPlaying && !forceBypassCooldown) return
        if (currentPlayer.repeatMode != Player.REPEAT_MODE_OFF) return
        if (repository.playbackState.value.isRemoteControlling) return
        if (currentPlayer.mediaItemCount <= 0) return
        if (endlessJob?.isActive == true) return

        val remaining = EndlessQueueHelper.countRemainingTracks(currentPlayer)
        if (!autoResumeIfEnded && remaining > endlessTriggerRemaining) return

        val nowMs = System.currentTimeMillis()
        if (!forceBypassCooldown && consecutiveEndlessFailures > 0) {
            val backoffMs = EndlessQueueHelper.computeBackoffMs(consecutiveEndlessFailures)
            if (nowMs - lastEndlessFailureMs < backoffMs) return
        }

        val expectedGen = queueGeneration.get()
        val request = transportIntent.generation
        val currentQueueIds = extractQueueTrackIds(currentPlayer)
        val excludeIds = EndlessQueueHelper.buildExcludeSongIds(
            currentQueueIds = currentQueueIds,
            sessionHistoryIds = sessionHistoryIds,
            pendingDropTrackIds = repository.pendingDropTrackIds.value,
        )
        val activeFallbackId = currentPlayer.currentMediaItem
            ?.let { AutoBrowseTree.resolveTrackId(it) }
            ?.takeIf { it.isNotBlank() }
        val playedSnapshot = recentPlayedIds.toList().ifEmpty { listOfNotNull(activeFallbackId) }
        val skippedSnapshot = recentSkippedIds.toList()

        repository.updateEndlessLoading(true)
        endlessJob = serviceScope.launch {
            try {
                val core = withContext(Dispatchers.IO) { awaitCore() }
                if (core == null) {
                    consecutiveEndlessFailures++
                    lastEndlessFailureMs = System.currentTimeMillis()
                    return@launch
                }
                if (!endlessSettingsLoaded && !offlinePlayback(currentPlayer)) {
                    loadEndlessSettingsFromCore(core)
                    if (!endlessEnabled || queueGeneration.get() != expectedGen) return@launch
                }

                val requestedFeel = endlessFeel
                val requestedCount = endlessBatchSize
                    .coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
                    .toUInt()
                val requestedIncludeDiscovery = endlessIncludeDiscovery

                val refill = FfiEndlessRequest(
                    recentPlayedIds = playedSnapshot,
                    recentSkippedIds = skippedSnapshot,
                    excludeSongIds = excludeIds,
                    feel = requestedFeel,
                    count = requestedCount,
                    includeDiscovery = requestedIncludeDiscovery,
                )
                val items = EndlessQueueHelper.loadRefillItems(core, refill, artAuthority) {
                    if (coreOrNull() !== core || player !== currentPlayer) null else offlinePlayback(currentPlayer)
                } ?: return@launch
                if (queueGeneration.get() != expectedGen || !endlessEnabled || coreOrNull() !== core) return@launch
                val playerNow = player ?: return@launch
                if (playerNow !== currentPlayer || playerNow.repeatMode != Player.REPEAT_MODE_OFF) return@launch
                if (repository.playbackState.value.isRemoteControlling) return@launch

                // Queue edits and pending drops can arrive while the songs are being resolved.
                val existingIds = extractQueueTrackIds(playerNow).toHashSet()
                val pendingDropsNow = repository.pendingDropTrackIds.value
                val newItems = items.filterNot { item ->
                    val id = AutoBrowseTree.resolveTrackId(item)
                    id in existingIds || id in pendingDropsNow
                }
                if (newItems.isEmpty()) {
                    consecutiveEndlessFailures++
                    lastEndlessFailureMs = System.currentTimeMillis()
                    return@launch
                }

                val insertStartIndex = playerNow.mediaItemCount
                val wasEnded = playerNow.playbackState == Player.STATE_ENDED
                val shouldResume = (autoResumeIfEnded || pendingAutoResumeOnEndlessAppend) && wasEnded &&
                    transportIntent.canResume(request, playerNow)
                val oldShuffleOrder = if (playerNow.shuffleModeEnabled) {
                    ShuffleOrderHelper.extractShuffleOrder(playerNow)
                } else {
                    null
                }
                isMutatingEndlessTail = true
                try {
                    playerNow.addMediaItems(newItems)
                    if (oldShuffleOrder != null && playerNow.shuffleModeEnabled) {
                        val newOrder = ShuffleOrderHelper.appendAtTail(
                            oldOrder = oldShuffleOrder,
                            insertRawIndex = insertStartIndex,
                            insertCount = newItems.size,
                        )
                        applyCustomShuffleOrder(playerNow, newOrder)
                    }
                    syncRepositoryQueueFromPlayer(playerNow)
                } finally {
                    isMutatingEndlessTail = false
                }
                consecutiveEndlessFailures = 0
                lastEndlessFailureMs = 0L
                pendingAutoResumeOnEndlessAppend = false

                if (shouldResume && insertStartIndex < playerNow.mediaItemCount) {
                    playerNow.seekTo(insertStartIndex, 0L)
                    playerNow.prepare()
                }
            } finally {
                repository.updateEndlessLoading(false)
            }
        }
    }

    private suspend fun startArtistRadioForTrack(
        core: CoreClient,
        seedTrackId: String,
        request: Long,
    ): Boolean {
        val currentPlayer = player ?: return false
        if (core.isOfflineOnly() || offlinePlayback(currentPlayer)) return false
        val seedArtistName = repository.playbackState.value.artist
        val radioItems = withContext(Dispatchers.IO) {
            val seedTrack = runCatching { core.getTrack(seedTrackId) }.getOrNull()
            val seedArtist = seedTrack?.artistName?.takeIf { it.isNotBlank() }
                ?: seedArtistName.takeIf { it.isNotBlank() }
            val radioLabel = seedTrack?.title?.takeIf { it.isNotBlank() }?.let { "$it Radio" }
                ?: seedArtist?.let { "$it Radio" }
                ?: "Track Radio"
            val radioTracks = runCatching {
                core.startRadio(
                    seedSongId = seedTrackId,
                    seedArtist = seedArtist,
                    limit = UNIFIED_RADIO_LIMIT,
                )
            }.getOrDefault(emptyList()).filterNot { it.songId == seedTrackId }
            EndlessQueueHelper.mapTracks(
                core = core,
                artAuthority = artAuthority,
                offlineOnly = false,
                tracks = radioTracks,
                isEndless = false,
                sourceLabelOverride = radioLabel,
            )
        }

        // A clear, a second selection or a different occurrence of the seed supersedes this request.
        if (radioItems.isEmpty() || player !== currentPlayer || core.isOfflineOnly() ||
            offlinePlayback(currentPlayer) || !transportIntent.canCommitRadio(request, currentPlayer, seedTrackId)
        ) return false

        queueGeneration.incrementAndGet()
        cancelEndlessJob()
        dropQueueCuts()
        behindPicks.forget()
        pendingAutoResumeOnEndlessAppend = false
        consecutiveEndlessFailures = 0
        lastEndlessFailureMs = 0L
        currentTrackIsAlbumContext = false
        updateReplayGainTarget(currentPlayer)
        isMutatingEndlessTail = true
        try {
            val resume = currentPlayer.playbackState == Player.STATE_ENDED &&
                transportIntent.canResume(request, currentPlayer)
            replaceUpcomingItemsOnPlayer(currentPlayer, radioItems)
            if (resume && currentPlayer.nextMediaItemIndex != C.INDEX_UNSET) {
                currentPlayer.seekTo(currentPlayer.nextMediaItemIndex, C.TIME_UNSET)
                currentPlayer.prepare()
            }
            syncRepositoryQueueFromPlayer(currentPlayer)
        } finally {
            isMutatingEndlessTail = false
        }
        return true
    }

    /** Keeps the song and its place, and waits for the listener. */
    private fun failPlayback(currentPlayer: Player, failure: PlaybackFailure) {
        currentPlayer.pause()
        repository.setNotice(PlaybackNotice.Failed(failure))
    }

    private fun tryAgainAfter(currentPlayer: Player, cause: PlaybackFailure, delayMs: Long) {
        val request = transportIntent.generation
        retryCause = cause
        repository.setNotice(PlaybackNotice.Trying)
        transientRetryJob?.cancel()
        transientRetryJob = serviceScope.launch {
            val left = if (cause == PlaybackFailure.OFFLINE) {
                withTimeoutOrNull(delayMs) { connections().first() }
                0L
            } else {
                delayMs
            }
            transportIntent.retry(request, currentPlayer, left) { player }
        }
    }

    /** Emits while this device has a connection, and as soon as it has one again. */
    private fun connections(): Flow<Unit> = callbackFlow {
        val manager = getSystemService(ConnectivityManager::class.java)
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
                if (capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) trySend(Unit)
            }
        }
        runCatching { manager.registerDefaultNetworkCallback(callback) }
        awaitClose { runCatching { manager.unregisterNetworkCallback(callback) } }
    }

    private fun skipToNextCachedTrack(
        currentPlayer: Player,
        core: CoreClient,
        failure: PlaybackFailure,
        @StringRes message: Int,
    ) {
        val error = currentPlayer.playerError
        val song = currentPlayer.currentMediaItem?.mediaId
        val currentIndex = currentPlayer.currentMediaItemIndex
        val queueIds = extractQueueTrackIds(currentPlayer)
        serviceScope.launch {
            val offlineIds = withContext(Dispatchers.IO) {
                PlaybackSessionStore.playableOfflineIds(core, queueIds)
            }
            val left = currentPlayer.currentMediaItem
            // A pause, another song or a new attempt ended this one.
            if (player !== currentPlayer || !currentPlayer.playWhenReady ||
                currentPlayer.playerError !== error || left?.mediaId != song
            ) return@launch
            val silenced = currentPlayer.playbackSuppressionReason != Player.PLAYBACK_SUPPRESSION_REASON_NONE
            if (!silenced && (currentPlayer.currentMediaItemIndex != currentIndex ||
                    extractQueueTrackIds(currentPlayer) != queueIds)
            ) {
                skipToNextCachedTrack(currentPlayer, core, failure, message)
                return@launch
            }
            val next = ShuffleOrderHelper.nextCachedIndex(currentPlayer, offlineIds)
            if (silenced || next == null) {
                failPlayback(currentPlayer, failure)
                return@launch
            }
            announceSkip(SkippedSong(left?.mediaMetadata?.title?.toString().orEmpty(), message))
            currentPlayer.seekTo(next, 0L)
            // prepare preserves playWhenReady, including a pause during recovery.
            currentPlayer.prepare()
        }
    }

    private fun announceSkip(song: SkippedSong) {
        repository.reportSkippedToSaved(song)
        val session = mediaLibrarySession ?: return
        val message = localizedContext().getString(song.message, song.title)
        for (controller in session.connectedControllers) {
            if (NotificationCustomLayout.isAndroidAutoController(session, controller)) {
                session.sendError(controller, SessionError(SessionError.ERROR_IO, message))
            }
        }
    }

    /** The listener reads that the song is tried again, and nothing of it is loaded yet. */
    private val waitsForAttempt: Boolean
        get() = repository.playbackState.value.notice == PlaybackNotice.Trying && player?.lostSource == true

    private fun tryAgainSoon() {
        player?.let { tryAgainAfter(it, retryCause, AutomaticAttempts.FIRST_DELAY_MS) }
    }

    /** [songStays] for a change of the songs around the current one. Its next attempt goes on waiting. */
    private fun supersedePlayback(
        transitionReason: Int? = null,
        queueReplaced: Boolean = false,
        songStays: Boolean = false,
    ): Long {
        val waiting = songStays && waitsForAttempt
        if (!songStays) resetTransientRetryState()
        pendingAutoResumeOnEndlessAppend = false
        if (queueReplaced && !isCuttingQueue) dropQueueCuts()
        val request = transportIntent.advance(transitionReason, queueReplaced = queueReplaced)
        if (waiting) tryAgainSoon()
        return request
    }

    private fun resetTransientRetryState() {
        transientRetryJob?.cancel()
        transientRetryJob = null
        automaticAttempts.reset()
    }

    private fun isDeviceOnline(): Boolean = runCatching {
        val cm = applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return@runCatching true
        val network = cm.activeNetwork ?: return@runCatching false
        val caps = cm.getNetworkCapabilities(network) ?: return@runCatching false
        caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
    }.getOrDefault(true)

    private fun captureSessionSnapshot(currentPlayer: Player?): SessionSnapshot? {
        if (currentPlayer == null) return null
        val queueIds = extractQueueTrackIds(currentPlayer)
        if (queueIds.isEmpty() || queueIds.size != currentPlayer.mediaItemCount) return null
        val snapshot = SessionSnapshot(
            queueTrackIds = queueIds,
            currentIndex = currentPlayer.currentMediaItemIndex.coerceAtLeast(0),
            positionMs = effectivePositionMs(currentPlayer),
            isPlaying = currentPlayer.isPlaying,
            sourceLabel = repository.playbackState.value.sourceLabel,
            shuffleOrder = if (currentPlayer.shuffleModeEnabled) {
                ShuffleOrderHelper.extractShuffleOrder(currentPlayer).toList()
            } else {
                emptyList()
            },
            endlessIndices = collectEndlessRawIndices(currentPlayer).toList(),
            pickIndices = queueIds.indices.filter { AutoBrowseTree.isNewPick(currentPlayer.getMediaItemAt(it)) },
            activePlay = scrobbleTracker.snapshot(),
        )
        // Viewing a downloads-only subset must not replace the full saved queue.
        if (snapshot == untouchedPhoneQueue) return null
        untouchedPhoneQueue = null
        return snapshot
    }

    private fun extractQueueTrackIds(currentPlayer: Player): List<String> {
        val count = currentPlayer.mediaItemCount
        if (count <= 0) return emptyList()
        val ids = ArrayList<String>(count)
        for (i in 0 until count) {
            val id = AutoBrowseTree.resolveTrackId(currentPlayer.getMediaItemAt(i))
            if (id.isNotBlank()) {
                ids.add(id)
            }
        }
        return ids
    }

    private fun extractQueueTrackMetas(currentPlayer: Player): List<QueueTrackMeta> {
        val count = currentPlayer.mediaItemCount
        if (count <= 0) return emptyList()
        val metas = ArrayList<QueueTrackMeta>(count)
        for (i in 0 until count) {
            val item = currentPlayer.getMediaItemAt(i)
            val id = AutoBrowseTree.resolveTrackId(item)
            if (id.isNotBlank()) {
                val extras = item.mediaMetadata.extras
                metas.add(
                    QueueTrackMeta(
                        trackId = id,
                        durationMs = item.mediaMetadata.durationMs ?: 0L,
                        isEndless = AutoBrowseTree.isEndlessFromExtras(extras),
                        reasonLabel = AutoBrowseTree.reasonLabelFromExtras(extras),
                    ),
                )
            }
        }
        return metas
    }

    private fun syncRepositoryQueueFromPlayer(currentPlayer: Player) {
        val queueMetas = extractQueueTrackMetas(currentPlayer)
        val queueIds = queueMetas.map { it.trackId }
        val currentIdx = currentPlayer.currentMediaItemIndex.coerceAtLeast(0)
        val shuffleOrder = if (currentPlayer.shuffleModeEnabled) {
            ShuffleOrderHelper.extractShuffleOrder(currentPlayer).toList()
        } else {
            emptyList()
        }
        repository.updateQueue(
            queueIds, currentIdx, queueMetas, shuffleOrder,
            hasOnlyPicks = QueueBehindPicks.playsOnlyPicks(currentPlayer),
        )
    }

    companion object {
        const val ACTION_RESTORE_PHONE_QUEUE: String = "org.soulbeet.media.RESTORE_PHONE_QUEUE"
        const val ACTION_SEEK_NON_SEEKABLE_STREAM: String = "org.soulbeet.media.SEEK_NON_SEEKABLE_STREAM"
        const val EXTRA_SEEK_TARGET_MS: String = "target_ms"
        private const val BACK_BUFFER_DURATION_MS: Int = 30_000
        private const val UNIFIED_RADIO_LIMIT: UInt = 20u
        private const val PROGRESS_POLL_INTERVAL_MS: Long = 1_000L
        private const val ELSEWHERE_POSITION_MS: Long = 5_000L
        private const val TASK_REMOVED_SAVE_TIMEOUT_MS: Long = 1_500L
        private const val MAX_COVER_ART_PREFETCH_BATCH: Int = 24
        private const val COVER_ART_PREFETCH_CONCURRENCY: Int = 2
        private const val COVER_ART_PREFETCH_SIZE_PX: UInt = 512u
        private const val PREFETCH_NOTIFY_COOLDOWN_MS: Long = 3_000L

        private fun persistSessionDetached(core: CoreClient?, snapshot: SessionSnapshot?) {
            if (core != null && snapshot != null) PlaybackSessionStore.enqueueSave(core, snapshot)
        }
    }
}
