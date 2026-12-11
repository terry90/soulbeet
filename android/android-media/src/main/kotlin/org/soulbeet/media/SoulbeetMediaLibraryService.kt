package org.soulbeet.media

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.HttpDataSource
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
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.guava.future
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessRequest
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessTrack
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiVoiceMatchKind
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.io.File
import java.util.Locale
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
    ): MediaItem? {
        if (mediaId == AutoBrowseTree.ROOT_ID) return AutoBrowseTree.rootMediaItem()
        if (mediaId == AutoBrowseTree.RECENT_ROOT_ID) return AutoBrowseTree.recentRootMediaItem()

        core.autoRootTabs().firstOrNull { it.id == mediaId }?.let { tab ->
            return AutoBrowseTree.mapNode(tab, artAuthority, packageName = packageName)
        }

        if (mediaId == AutoBrowseTree.LIB_OFFLINE ||
            mediaId == AutoBrowseTree.LIB_RECENT ||
            mediaId == AutoBrowseTree.LIB_RECENT_ARTISTS ||
            mediaId.startsWith(AutoBrowseTree.PREFIX_AZ) ||
            mediaId.startsWith(AutoBrowseTree.PREFIX_AZ_ALBUM)
        ) {
            val libNode = runCatching { core.autoChildren(AutoBrowseTree.TAB_LIBRARY) }
                .getOrDefault(emptyList())
                .firstOrNull { it.id == mediaId }
            if (libNode != null) {
                return AutoBrowseTree.mapNode(
                    node = libNode,
                    artAuthority = artAuthority,
                    packageName = packageName,
                    isArtCached = AutoBrowseTree.isArtLocallyCached(core, libNode.coverArtId),
                )
            }
        }

        if (mediaId == AutoBrowseTree.FOR_YOU_TRIAGE || mediaId == AutoBrowseTree.FOR_YOU_DRIVE_MIX) {
            val forYouNode = runCatching { core.autoChildren(AutoBrowseTree.TAB_FOR_YOU) }
                .getOrDefault(emptyList())
                .firstOrNull { it.id == mediaId }
            if (forYouNode != null) {
                return AutoBrowseTree.mapNode(
                    node = forYouNode,
                    artAuthority = artAuthority,
                    packageName = packageName,
                    isArtCached = AutoBrowseTree.isArtLocallyCached(core, forYouNode.coverArtId),
                )
            }
        }

        if (mediaId == AutoBrowseTree.PLAYLIST_STARRED) {
            val starredNode = runCatching { core.autoChildren(AutoBrowseTree.TAB_PLAYLISTS) }
                .getOrDefault(emptyList())
                .firstOrNull { it.id == mediaId }
            if (starredNode != null) {
                return AutoBrowseTree.mapNode(
                    node = starredNode,
                    artAuthority = artAuthority,
                    packageName = packageName,
                    isArtCached = AutoBrowseTree.isArtLocallyCached(core, starredNode.coverArtId),
                )
            }
        }

        if (mediaId == AutoBrowseTree.RADIO_SHUFFLE ||
            mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_MOOD) ||
            mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_GENRE)
        ) {
            val radioNode = runCatching { core.autoChildren(AutoBrowseTree.TAB_RADIO) }
                .getOrDefault(emptyList())
                .firstOrNull { it.id == mediaId }
            if (radioNode != null) {
                return AutoBrowseTree.mapNode(
                    node = radioNode,
                    artAuthority = artAuthority,
                    packageName = packageName,
                    isArtCached = AutoBrowseTree.isArtLocallyCached(core, radioNode.coverArtId),
                )
            }
        }

        if (mediaId.startsWith(AutoBrowseTree.PREFIX_PLAYLIST)) {
            val playlistId = mediaId.removePrefix(AutoBrowseTree.PREFIX_PLAYLIST)
            val playlist = runCatching { core.listPlaylists() }
                .getOrDefault(emptyList())
                .firstOrNull { it.id == playlistId }
            if (playlist != null) {
                val artworkUri = playlist.slug?.takeIf { it.isNotBlank() }?.let { slug ->
                    CoverArtContentProvider.sleeveUriFor(artAuthority, slug)
                } ?: playlist.coverArtId?.takeIf { it.isNotBlank() }?.let { cid ->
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
        val isCached = runCatching {
            core.listOfflineTracks().any { it.trackId == track.id }
        }.getOrDefault(false)

        return AutoBrowseTree.mapTrack(
            track = track,
            artAuthority = artAuthority,
            isOfflineCached = isCached,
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
    ): HydratedQueueResult {
        if (requestedItems.isEmpty()) {
            return HydratedQueueResult(emptyList(), 0, C.TIME_UNSET)
        }

        if (requestedItems.size == 1) {
            val single = requestedItems[0]
            val searchQuery = single.requestMetadata.searchQuery?.trim()

            // 1. Google Assistant voice search (`playFromSearch` -> `requestMetadata.searchQuery`)
            if (!searchQuery.isNullOrBlank()) {
                val items = executeVoiceSearch(core, searchQuery, artAuthority)
                return HydratedQueueResult(
                    items = items,
                    startIndex = 0,
                    startPositionMs = C.TIME_UNSET,
                )
            }

            // 2. Generic "Hey Google, play music" (blank mediaId + blank searchQuery)
            if (single.mediaId.isBlank()) {
                return resolveGenericPlayMusic(core, artAuthority)
            }

            // 3. Contextual track tap inside a container (`ctx:<parentId>|track:<trackId>`)
            val contextual = AutoBrowseTree.parseContextualTrackId(single.mediaId)
            if (contextual != null) {
                val containerItems = expandContainerToTracks(
                    core = core,
                    containerId = contextual.parentId,
                    fallbackLabel = single.mediaMetadata.extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL),
                    artAuthority = artAuthority,
                )
                val tappedIdx = containerItems.indexOfFirst { it.mediaId == contextual.trackId }
                if (tappedIdx >= 0) {
                    val safePos = if (startPositionMs == C.TIME_UNSET) C.TIME_UNSET else startPositionMs.coerceAtLeast(0L)
                    return HydratedQueueResult(
                        items = containerItems,
                        startIndex = tappedIdx,
                        startPositionMs = safePos,
                    )
                }
            }
        }

        val hydrated = hydrateMediaItems(core, requestedItems, artAuthority)
        val safeIndex = when {
            hydrated.isEmpty() -> 0
            requestedItems.size == 1 && hydrated.size > 1 -> 0
            startIndex == C.INDEX_UNSET -> 0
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
    )

    suspend fun hydrateMediaItems(
        core: CoreClient,
        requestedItems: List<MediaItem>,
        artAuthority: String,
    ): List<MediaItem> {
        val offlineIds = runCatching {
            core.listOfflineTracks().mapTo(HashSet()) { it.trackId }
        }.getOrDefault(emptySet())
        var cachedDiscoveryTracks: List<FfiDiscoveryTrack>? = null

        val resolvedTracks = mutableListOf<HydratedTrackSpec>()

        for (item in requestedItems) {
            val searchQuery = item.requestMetadata.searchQuery?.trim()
            if (!searchQuery.isNullOrBlank()) {
                val voiceMatch = runCatching { core.voiceSearch(searchQuery) }.getOrNull()
                if (voiceMatch != null && voiceMatch.trackIds.isNotEmpty()) {
                    appendTracksByIds(
                        core = core,
                        trackIds = voiceMatch.trackIds,
                        sourceLabel = voiceMatch.label,
                        isAlbumContext = voiceMatch.kind == FfiVoiceMatchKind.ALBUM,
                        out = resolvedTracks,
                    )
                }
                continue
            }

            val mediaId = item.mediaId
            when {
                mediaId.isBlank() -> {
                    val fallback = resolveGenericPlayMusic(core, artAuthority)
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
                    val childNodes = runCatching { core.autoChildren(mediaId) }.getOrDefault(emptyList())
                    val ids = childNodes
                        .filter { it.kind == FfiAutoNodeKind.TRACK }
                        .map { AutoBrowseTree.extractTrackId(it.id) }
                    val label = resolveContainerSourceLabel(core, mediaId, item.mediaMetadata.title?.toString())
                    appendTracksByIds(
                        core = core,
                        trackIds = ids,
                        sourceLabel = label,
                        isAlbumContext = mediaId.startsWith(AutoBrowseTree.PREFIX_ALBUM),
                        out = resolvedTracks,
                    )
                }

                mediaId.startsWith(AutoBrowseTree.PREFIX_RADIO_ARTIST) -> {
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
                    val ids = collectArtistTrackIds(core, artistId)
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
                    val track = runCatching { core.getTrack(trackId) }.getOrNull()
                    if (track != null) {
                        val extras = item.mediaMetadata.extras
                        val requestedDiscovery =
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
                            track.copy(isDiscovery = effectiveDiscovery)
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
                            ),
                        )
                    }
                }
            }
        }

        return resolvedTracks.map { spec ->
            AutoBrowseTree.mapTrack(
                track = spec.track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(spec.track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(spec.track.id),
                sourceLabel = spec.sourceLabel,
                isArtCached = AutoBrowseTree.isArtLocallyCached(core, spec.track.coverArtId),
                isAlbumContext = spec.isAlbumContext,
                isEndless = spec.isEndless,
                reasonLabel = spec.reasonLabel,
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
     * - If SQLite marks `freshTrack.isDiscovery == true`, returns `true`.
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
        if (freshTrack.isDiscovery) return true
        if (!requestedPendingDiscovery || freshTrack.starred) return false
        val matchingStatuses = discoveryTracks
            .asSequence()
            .filter { it.songId == freshTrack.id }
            .map { it.status.trim().lowercase(Locale.US) }
            .toList()
        if (matchingStatuses.isEmpty()) return true
        if (matchingStatuses.any { it == "pending" }) return true
        return matchingStatuses.none { it == "promoted" || it == "removed" }
    }

    /**
     * Builds the refreshed [TrackActionContext] after loading [freshTrack] from SQLite, preserving
     * [baseContext.isPendingDiscovery] whenever the track has not been starred or explicitly
     * resolved (`promoted`/`removed`) in `discovery_tracks`.
     */
    internal suspend fun refreshTrackActionContext(
        core: CoreClient,
        baseContext: TrackActionContext,
        freshTrack: FfiTrack,
    ): TrackActionContext {
        val discoveryTracks = if (baseContext.isPendingDiscovery && !freshTrack.isDiscovery && !freshTrack.starred) {
            runCatching { core.listDiscoveryTriage(pendingOnly = false) }.getOrDefault(emptyList())
        } else {
            emptyList()
        }
        val isPendingDiscovery = resolvePendingDiscovery(
            requestedPendingDiscovery = baseContext.isPendingDiscovery,
            freshTrack = freshTrack,
            discoveryTracks = discoveryTracks,
        )
        val pendingDiscoveryId = if (isPendingDiscovery) {
            baseContext.discoveryTrackId ?: discoveryTracks.firstOrNull {
                it.songId == freshTrack.id && it.status.trim().equals("pending", ignoreCase = true)
            }?.id
        } else {
            null
        }
        return TrackActionContext(
            trackId = freshTrack.id,
            isPendingDiscovery = isPendingDiscovery,
            isStarred = freshTrack.starred,
            userRating = freshTrack.userRating.toInt(),
            discoveryTrackId = pendingDiscoveryId,
        )
    }

    suspend fun executeVoiceSearch(
        core: CoreClient,
        query: String,
        artAuthority: String,
    ): List<MediaItem> {
        val match = runCatching { core.voiceSearch(query) }.getOrNull() ?: return emptyList()
        if (match.trackIds.isEmpty()) return emptyList()

        val offlineIds = runCatching {
            core.listOfflineTracks().mapTo(HashSet()) { it.trackId }
        }.getOrDefault(emptySet())

        val tracksById = runCatching { core.getTracksByIds(match.trackIds) }
            .getOrDefault(emptyList())
            .associateBy { it.id }

        val isAlbumMatch = match.kind == FfiVoiceMatchKind.ALBUM
        return match.trackIds.mapNotNull { id ->
            val track = tracksById[id] ?: return@mapNotNull null
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = match.label,
                isArtCached = AutoBrowseTree.isArtLocallyCached(core, track.coverArtId),
                isAlbumContext = isAlbumMatch,
            )
        }
    }

    suspend fun collectArtistTrackIds(core: CoreClient, artistId: String): List<String> {
        val albumNodes = runCatching {
            core.autoChildren("${AutoBrowseTree.PREFIX_ARTIST}$artistId")
        }.getOrDefault(emptyList())

        val trackIds = ArrayList<String>()
        for (albumNode in albumNodes) {
            if (trackIds.size >= MAX_RADIO_QUEUE_SIZE) break
            val childTracks = runCatching { core.autoChildren(albumNode.id) }.getOrDefault(emptyList())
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
            containerId == AutoBrowseTree.PLAYLIST_STARRED -> "Starred Favorites"
            containerId == AutoBrowseTree.LIB_OFFLINE -> "Offline Downloaded"
            containerId == AutoBrowseTree.FOR_YOU_TRIAGE -> "Discovery Triage"
            containerId == AutoBrowseTree.RADIO_SHUFFLE -> "Library Shuffle"
            containerId.startsWith(AutoBrowseTree.PREFIX_RADIO_MOOD) -> {
                when (containerId.removePrefix(AutoBrowseTree.PREFIX_RADIO_MOOD)) {
                    "upbeat" -> "Upbeat Radio"
                    "chill" -> "Chill Radio"
                    "late_night" -> "Late Night Radio"
                    else -> "Mood Radio"
                }
            }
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
    ): List<MediaItem> {
        val childNodes = runCatching { core.autoChildren(containerId) }.getOrDefault(emptyList())
        val trackIds = childNodes
            .filter { it.kind == FfiAutoNodeKind.TRACK }
            .map { AutoBrowseTree.extractTrackId(it.id) }
        if (trackIds.isEmpty()) return emptyList()

        val sourceLabel = resolveContainerSourceLabel(core, containerId, fallbackLabel)
        val offlineIds = runCatching {
            core.listOfflineTracks().mapTo(HashSet()) { it.trackId }
        }.getOrDefault(emptySet())
        val tracksById = runCatching { core.getTracksByIds(trackIds) }
            .getOrDefault(emptyList())
            .associateBy { it.id }

        val isAlbumContainer = containerId.startsWith(AutoBrowseTree.PREFIX_ALBUM)
        return trackIds.mapNotNull { id ->
            val track = tracksById[id] ?: return@mapNotNull null
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabel,
                isArtCached = AutoBrowseTree.isArtLocallyCached(core, track.coverArtId),
                isAlbumContext = isAlbumContainer,
            )
        }
    }

    private suspend fun resolveGenericPlayMusic(
        core: CoreClient,
        artAuthority: String,
    ): HydratedQueueResult {
        val restored = PlaybackSessionStore.restoreSession(core, artAuthority)
        if (restored != null && restored.items.isNotEmpty()) {
            return HydratedQueueResult(
                items = restored.items,
                startIndex = restored.startIndex,
                startPositionMs = restored.startPositionMs,
            )
        }

        // Fall back to first playable For You mix/playlist
        val forYouNodes = runCatching { core.autoChildren(AutoBrowseTree.TAB_FOR_YOU) }
            .getOrDefault(emptyList())
        for (node in forYouNodes) {
            val tracks = expandContainerToTracks(core, node.id, node.title, artAuthority)
            if (tracks.isNotEmpty()) {
                return HydratedQueueResult(tracks, 0, C.TIME_UNSET)
            }
        }

        // Fall back to offline downloaded tracks
        val offlineTracks = expandContainerToTracks(
            core = core,
            containerId = AutoBrowseTree.LIB_OFFLINE,
            fallbackLabel = "Offline Downloaded",
            artAuthority = artAuthority,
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

    private suspend fun appendTracksByIds(
        core: CoreClient,
        trackIds: List<String>,
        sourceLabel: String?,
        isAlbumContext: Boolean,
        out: MutableList<HydratedTrackSpec>,
    ) {
        if (trackIds.isEmpty()) return
        val byId = runCatching { core.getTracksByIds(trackIds) }
            .getOrDefault(emptyList())
            .associateBy { it.id }
        for (id in trackIds) {
            val track = byId[id] ?: continue
            out.add(HydratedTrackSpec(track, sourceLabel, isAlbumContext))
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
    private val scrobbleTracker = ScrobbleTracker()
    private val searchResultCache = BoundedSearchCache()
    private val replayGainAudioProcessor = ReplayGainAudioProcessor()

    private var player: ExoPlayer? = null
    private var dataSourceFactory: SoulbeetDataSourceFactory? = null
    private var mediaLibrarySession: MediaLibrarySession? = null
    private var progressPollingJob: Job? = null
    private var trackRefreshJob: Job? = null
    private var transientRetryJob: Job? = null
    private var transientRetryCount: Int = 0
    private var transientRetryMediaId: String? = null
    private var streamBaseOffsetMs: Long = 0L
    private var isReloadingForTimeOffset: Boolean = false
    private var currentTrackContext: TrackActionContext? = null
    private var currentTrackReplayGain: ReplayGainMetadata? = null
    private var currentTrackIsAlbumContext: Boolean = false
    private var trackContextGeneration: Long = 0L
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
    private val radioRequestGeneration = AtomicLong(0L)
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

    private fun coreOrNull(): CoreClient? = SoulbeetCoreProvider.getOrNull()

    private suspend fun awaitCore(): CoreClient? = SoulbeetCoreProvider.awaitOrNull()

    override fun onCreate() {
        super.onCreate()
        setMediaNotificationProvider(SoulbeetMediaNotificationProvider(this))

        val monitor = NetworkQualityMonitor(this) { isUnmetered ->
            repository.setIsUnmeteredNetwork(isUnmetered)
        }
        monitor.start()
        networkQualityMonitor = monitor
        repository.setIsUnmeteredNetwork(monitor.isUnmetered.value)

        val dsFactory = SoulbeetDataSourceFactory(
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
                        reconcileSeekableOffsetPromotion(expectedTrackId = trackId)
                    }
                }
            },
        )
        dataSourceFactory = dsFactory

        val extractorsFactory = DefaultExtractorsFactory()
            .setConstantBitrateSeekingEnabled(true)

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

        val exoPlayer = ExoPlayer.Builder(this, renderersFactory)
            .setMediaSourceFactory(DefaultMediaSourceFactory(dsFactory, extractorsFactory))
            .setLoadControl(loadControl)
            .setAudioAttributes(audioAttributes, /* handleAudioFocus = */ true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()

        exoPlayer.addListener(playerListener)
        player = exoPlayer

        sleepTimerController = SleepTimerController(
            scope = serviceScope,
            isPlaying = { player?.isPlaying == true },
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
                }
        }

        val sessionBuilder = MediaLibrarySession.Builder(this, exoPlayer, libraryCallback)
        packageManager.getLaunchIntentForPackage(packageName)?.let { launchIntent ->
            launchIntent.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            val sessionActivityPendingIntent = PendingIntent.getActivity(
                this,
                0,
                launchIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            sessionBuilder.setSessionActivity(sessionActivityPendingIntent)
        }
        mediaLibrarySession = sessionBuilder.build()

        // Refresh Android Auto & lockscreen custom layouts live when Settings change the secondary library action.
        serviceScope.launch {
            repository.playbackState
                .map { it.librarySecondaryAction }
                .distinctUntilChanged()
                .drop(1)
                .collect { secondaryAction ->
                    publishControllerCustomLayouts(currentTrackContext, secondaryAction)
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
                loadEndlessSettingsFromCore(core)
            }
        }

        // Keep service Endless tuning parameters in sync with Settings UI edits.
        serviceScope.launch {
            repository.playbackState
                .map {
                    Triple(
                        it.endlessBatchSize,
                        it.endlessTriggerRemaining,
                        it.endlessIncludeDiscovery,
                    )
                }
                .distinctUntilChanged()
                .drop(1)
                .collect { (batchSize, triggerRemaining, includeDiscovery) ->
                    endlessBatchSize = batchSize.coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
                    endlessTriggerRemaining = triggerRemaining.coerceIn(
                        MIN_ENDLESS_TRIGGER_REMAINING,
                        MAX_ENDLESS_TRIGGER_REMAINING,
                    )
                    endlessIncludeDiscovery = includeDiscovery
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
    }

    private fun maybeRefreshStaleAutoMixes(core: CoreClient, offlineOnly: Boolean = false) {
        if (offlineOnly || core.isOfflineOnly() || !isDeviceOnline()) return
        serviceScope.launch(Dispatchers.IO) {
            autoMixesRefreshCoordinator.maybeRefresh(core = core, offlineOnly = offlineOnly)
        }
    }

    private suspend fun notifyAutoMixTabsChanged() {
        if (mediaLibrarySession == null) return
        val core = withContext(Dispatchers.IO) { coreOrNull() } ?: return
        val offlineOnly = repository.playbackState.value.offlineOnly || core.isOfflineOnly()
        val (forYouCount, playlistsCount) = try {
            withContext(Dispatchers.IO) {
                val fy = core.autoChildrenWithOffline(AutoBrowseTree.TAB_FOR_YOU, offlineOnly).size
                val pl = core.autoChildrenWithOffline(AutoBrowseTree.TAB_PLAYLISTS, offlineOnly).size
                fy to pl
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            return
        }
        val activeSession = mediaLibrarySession ?: return
        activeSession.notifyChildrenChanged(AutoBrowseTree.TAB_FOR_YOU, forYouCount, null)
        activeSession.notifyChildrenChanged(AutoBrowseTree.TAB_PLAYLISTS, playlistsCount, null)
    }

    private fun updateReplayGainTarget(currentPlayer: ExoPlayer? = player) {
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

    override fun onTaskRemoved(rootIntent: Intent?) {
        val currentPlayer = player
        val snapshot = captureSessionSnapshot(currentPlayer)
        val core = coreOrNull()
        val shouldStop = currentPlayer == null || !currentPlayer.playWhenReady || currentPlayer.mediaItemCount == 0
        if (!shouldStop) {
            persistSessionDetached(core, snapshot)
            return
        }
        serviceScope.launch {
            try {
                if (core != null && snapshot != null) {
                    withTimeoutOrNull(TASK_REMOVED_SAVE_TIMEOUT_MS) {
                        withContext(Dispatchers.IO) {
                            runCatching {
                                PlaybackSessionStore.saveSession(
                                    core = core,
                                    queueTrackIds = snapshot.queueTrackIds,
                                    currentIndex = snapshot.currentIndex,
                                    positionMs = snapshot.positionMs,
                                    isPlaying = snapshot.isPlaying,
                                    sourceLabel = snapshot.sourceLabel,
                                )
                            }
                        }
                    }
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

        // Release MediaLibrarySession BEFORE releasing ExoPlayer per Media3 lifecycle contract.
        mediaLibrarySession?.release()
        mediaLibrarySession = null

        if (currentPlayer != null) {
            currentPlayer.removeListener(playerListener)
            currentPlayer.release()
        }
        player = null
        clearStreamBaseOffset()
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
            val availableSessionCommands = MediaSession.ConnectionResult.DEFAULT_SESSION_AND_LIBRARY_COMMANDS
                .buildUpon()
                .apply {
                    for (cmd in AutoCustomActions.ALL_SESSION_COMMANDS) {
                        add(cmd)
                    }
                    add(SessionCommand(ACTION_SEEK_NON_SEEKABLE_STREAM, Bundle.EMPTY))
                }
                .build()

            val secondaryAction = repository.playbackState.value.librarySecondaryAction
            val customLayout = if (NotificationCustomLayout.isAndroidAutoController(session, controller)) {
                AutoCustomActions.buildCustomLayout(
                    trackContext = currentTrackContext,
                    secondaryLibraryAction = secondaryAction,
                )
            } else {
                NotificationCustomLayout.buildNotificationCustomLayout(
                    trackContext = currentTrackContext,
                    secondaryLibraryAction = secondaryAction,
                )
            }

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
                .setAvailableSessionCommands(availableSessionCommands)
                .setCustomLayout(customLayout)
                .build()
        }

        override fun onGetLibraryRoot(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<MediaItem>> = serviceScope.future {
            val rootExtras = Bundle().apply {
                putBoolean(AutoBrowseTree.EXTRAS_KEY_CONTENT_STYLE_SUPPORTED, true)
                putBoolean(AutoBrowseTree.EXTRAS_KEY_SEARCH_SUPPORTED, true)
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
                AutoBrowseTree.recentRootMediaItem()
            } else {
                AutoBrowseTree.rootMediaItem()
            }
            LibraryResult.ofItem(rootItem, responseParams)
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
                    ?: return@future LibraryResult.ofError(SessionError.ERROR_INVALID_STATE)
                val offlineOnly = (params?.isOffline == true) || core.isOfflineOnly()
                val pageResult = try {
                    AutoBrowseTree.loadChildrenWithTotal(
                        core = core,
                        parentId = parentId,
                        page = page,
                        pageSize = pageSize,
                        artAuthority = artAuthority,
                        offlineOnly = offlineOnly,
                        packageName = applicationContext.packageName,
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
                if (mediaId == AutoBrowseTree.ROOT_ID) {
                    return@future LibraryResult.ofItem(AutoBrowseTree.rootMediaItem(), null)
                }
                if (mediaId == AutoBrowseTree.RECENT_ROOT_ID) {
                    return@future LibraryResult.ofItem(AutoBrowseTree.recentRootMediaItem(), null)
                }
                val core = awaitCore()
                    ?: return@future LibraryResult.ofError(SessionError.ERROR_INVALID_STATE)
                val resolved = MediaLibraryResolver.resolveItemById(
                    core = core,
                    mediaId = mediaId,
                    artAuthority = artAuthority,
                    packageName = applicationContext.packageName,
                ) ?: return@future LibraryResult.ofError(SessionError.ERROR_BAD_VALUE)
                LibraryResult.ofItem(resolved, null)
            }

        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> =
            serviceScope.future(Dispatchers.IO) {
                val core = awaitCore() ?: return@future mutableListOf()
                MediaLibraryResolver.hydrateMediaItems(core, mediaItems, artAuthority).toMutableList()
            }

        override fun onSetMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
            startIndex: Int,
            startPositionMs: Long,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> =
            serviceScope.future(Dispatchers.IO) {
                var preparedPin: PendingPinnedShuffle? = null
                val gen = withContext(Dispatchers.Main.immediate) {
                    preparedPin = pendingPinnedShuffleStart?.takeIf { it.generation == queueGeneration.get() }
                    val nextGen = queueGeneration.incrementAndGet()
                    radioRequestGeneration.incrementAndGet()
                    cancelEndlessJob()
                    pendingAutoResumeOnEndlessAppend = false
                    consecutiveEndlessFailures = 0
                    lastEndlessFailureMs = 0L
                    lastShuffleOrder = null
                    pendingPinnedShuffleStart = null
                    nextGen
                }
                val core = awaitCore()
                    ?: return@future MediaSession.MediaItemsWithStartPosition(
                        emptyList(),
                        C.INDEX_UNSET,
                        C.TIME_UNSET,
                    )
                val resolved = MediaLibraryResolver.resolveSetMediaItems(
                    core = core,
                    requestedItems = mediaItems,
                    startIndex = startIndex,
                    startPositionMs = startPositionMs,
                    artAuthority = artAuthority,
                )
                withContext(Dispatchers.Main.immediate) {
                    val wantPinnedShuffle = player?.shuffleModeEnabled == true || preparedPin != null
                    if (wantPinnedShuffle && resolved.items.isNotEmpty() && queueGeneration.get() == gen) {
                        val pinStart = preparedPin
                            ?.takeIf { it.expectedItemCount == resolved.items.size }
                            ?.startIndex
                            ?.coerceIn(0, resolved.items.lastIndex)
                            ?: resolved.startIndex.coerceIn(0, resolved.items.lastIndex)
                        pendingPinnedShuffleStart = PendingPinnedShuffle(
                            generation = gen,
                            startIndex = pinStart,
                            expectedItemCount = resolved.items.size,
                        )
                    }
                }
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
                val core = awaitCore()
                    ?: return@future LibraryResult.ofError(SessionError.ERROR_INVALID_STATE)
                val normalizedKey = query.trim().lowercase()
                val offlineOnly = (params?.isOffline == true) || core.isOfflineOnly()
                val items = MediaLibraryResolver.executeVoiceSearch(core, query, artAuthority)
                searchResultCache.put(normalizedKey, offlineOnly, items)
                withContext(Dispatchers.Main.immediate) {
                    session.notifySearchResultChanged(browser, query, items.size, params)
                }
                LibraryResult.ofVoid(params)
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
                val core = awaitCore()
                    ?: return@future LibraryResult.ofError(SessionError.ERROR_INVALID_STATE)
                val normalizedKey = query.trim().lowercase()
                val offlineOnly = (params?.isOffline == true) || core.isOfflineOnly()
                val items = searchResultCache.get(normalizedKey, offlineOnly)
                    ?: MediaLibraryResolver.executeVoiceSearch(core, query, artAuthority).also {
                        searchResultCache.put(normalizedKey, offlineOnly, it)
                    }
                val paged = AutoBrowseTree.paginate(items, page, pageSize)
                LibraryResult.ofItemList(ImmutableList.copyOf(paged), params)
            }

        override fun onPlaybackResumption(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> =
            serviceScope.future(Dispatchers.IO) {
                val core = awaitCore()
                    ?: throw UnsupportedOperationException("SoulbeetCore is not initialized for resumption")
                val restored = PlaybackSessionStore.restoreSession(
                    core = core,
                    artAuthority = artAuthority,
                ) ?: throw UnsupportedOperationException("No persisted playback session to resume")
                MediaSession.MediaItemsWithStartPosition(
                    restored.items,
                    restored.startIndex,
                    restored.startPositionMs,
                )
            }

        override fun onCustomCommand(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            customCommand: SessionCommand,
            args: Bundle,
        ): ListenableFuture<SessionResult> = serviceScope.future(Dispatchers.Main.immediate) {
            val action = customCommand.customAction
            if (action == ACTION_SEEK_NON_SEEKABLE_STREAM) {
                return@future handleSeekNonSeekableStream(args, customCommand.customExtras)
            }
            if (action == AutoCustomActions.ACTION_PREPARE_PINNED_SHUFFLE) {
                return@future handlePreparePinnedShuffle(args, customCommand.customExtras)
            }
            if (isSleepTimerCustomAction(action)) {
                return@future handleSleepTimerCustomCommand(action, args, customCommand.customExtras)
            }
            if (isQueueCustomAction(action)) {
                val core = withContext(Dispatchers.IO) { awaitCore() }
                return@future handleQueueCustomCommand(action, args, customCommand.customExtras, core)
            }
            if (isEndlessCustomAction(action)) {
                val core = withContext(Dispatchers.IO) { awaitCore() }
                return@future handleEndlessCustomCommand(action, args, customCommand.customExtras, core)
            }

            val core = withContext(Dispatchers.IO) { awaitCore() }
                ?: return@future SessionResult(SessionError.ERROR_INVALID_STATE)

            // All player, MediaSession, and currentTrackContext access stays strictly on Main.
            val handler = AutoCustomActions.ActionHandler(
                core = core,
                ioDispatcher = Dispatchers.IO,
                secondaryLibraryActionProvider = { repository.playbackState.value.librarySecondaryAction },
                currentTrackContextProvider = { currentTrackContext },
                onUpdateTrackContext = { updated ->
                    trackContextGeneration++
                    currentTrackContext = updated
                    if (updated != null) {
                        repository.updateTrackContext(updated)
                    } else {
                        repository.clearActiveTrack()
                    }
                },
                onRefreshCustomLayout = { _ ->
                    publishControllerCustomLayouts(
                        trackContext = currentTrackContext,
                        secondaryAction = repository.playbackState.value.librarySecondaryAction,
                    )
                },
                onSkipToNext = {
                    val p = player
                    val droppedId = currentTrackContext?.trackId
                    if (p != null && !droppedId.isNullOrBlank()) {
                        AutoBrowseTree.removeTrackFromQueue(p, droppedId)
                    } else if (p != null && p.mediaItemCount > 1 && p.nextMediaItemIndex != C.INDEX_UNSET) {
                        p.seekTo(p.nextMediaItemIndex, C.TIME_UNSET)
                        true
                    } else {
                        p?.stop()
                        false
                    }
                },
                onRemoveTrackFromQueue = { droppedId ->
                    val p = player
                    if (p != null && droppedId.isNotBlank()) {
                        AutoBrowseTree.removeTrackFromQueue(p, droppedId)
                    } else {
                        false
                    }
                },
                onStartTrackRadio = { seedTrackId ->
                    startArtistRadioForTrack(core, seedTrackId)
                },
                onMutationEnqueued = {
                    runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(applicationContext) }
                },
            )

            handler.handle(action)
        }
    }

    private val playerListener = object : Player.Listener {
        override fun onPositionDiscontinuity(
            oldPosition: Player.PositionInfo,
            newPosition: Player.PositionInfo,
            reason: Int,
        ) {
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
                if (!isReloadingForTimeOffset &&
                    currentPlayer.isCurrentMediaItemSeekable &&
                    streamBaseOffsetMs != 0L
                ) {
                    val activeId = currentPlayer.currentMediaItem?.let { AutoBrowseTree.resolveTrackId(it) }
                    clearStreamBaseOffset(activeId)
                }
                val durMs = currentPlayer.duration.takeIf { it > 0L }
                    ?: repository.playbackState.value.durationMs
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
            sleepTimerController?.onMediaItemTransition(reason)
            handleTrackTransition(currentPlayer, mediaItem, reason)
        }

        override fun onTimelineChanged(timeline: androidx.media3.common.Timeline, reason: Int) {
            val currentPlayer = player ?: return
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
            if (shuffleModeEnabled && !isApplyingCustomShuffleOrder && !hasActivePendingPin && currentPlayer.mediaItemCount > 0) {
                val curIdx = currentPlayer.currentMediaItemIndex.coerceIn(0, currentPlayer.mediaItemCount - 1)
                val endlessIndices = collectEndlessRawIndices(currentPlayer)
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
            val durMs = currentPlayer.duration.takeIf { it > 0L }
                ?: currentState.durationMs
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

            scrobbleTracker.onPlayingStateChanged(isPlaying, durMs)?.let { event ->
                dispatchScrobbleEvent(event)
            }

            if (isPlaying) {
                pendingAutoResumeOnEndlessAppend = false
                resetTransientRetryState()
                startProgressPolling()
            } else {
                progressPollingJob?.cancel()
                progressPollingJob = null
                persistSessionDetached(coreOrNull(), captureSessionSnapshot(currentPlayer))
            }
        }

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            val currentPlayer = player ?: return
            val currentState = repository.playbackState.value
            val durMs = currentPlayer.duration.takeIf { it > 0L }
                ?: currentState.durationMs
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
            if (playbackState == Player.STATE_READY) {
                val promotedTargetMs = reconcileSeekableOffsetPromotion()
                if (promotedTargetMs != null) {
                    return
                }
            }
            if ((playbackState == Player.STATE_IDLE && !isReloadingForTimeOffset) ||
                playbackState == Player.STATE_ENDED
            ) {
                val activeTrackId = if (playbackState == Player.STATE_ENDED) {
                    currentPlayer.currentMediaItem
                        ?.let { AutoBrowseTree.resolveTrackId(it) }
                        ?.takeIf { it.isNotBlank() }
                } else {
                    null
                }
                clearStreamBaseOffset(activeTrackId)
            }
            val currentState = repository.playbackState.value
            val durMs = currentPlayer.duration.takeIf { it > 0L }
                ?: currentState.durationMs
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
            if (playbackState == Player.STATE_ENDED &&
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
            repository.setLastError(error.localizedMessage ?: "Playback failed")
            val currentPlayer = player ?: return
            val core = coreOrNull() ?: return
            val currentItemId = currentPlayer.currentMediaItem?.mediaId
            if (currentItemId != transientRetryMediaId) {
                transientRetryJob?.cancel()
                transientRetryJob = null
                transientRetryMediaId = currentItemId
                transientRetryCount = 0
            }
            if (isTransientNetworkOrIoError(error) &&
                !core.isOfflineOnly() &&
                isDeviceOnline() &&
                transientRetryCount < MAX_TRANSIENT_PLAYBACK_RETRIES
            ) {
                val attempt = ++transientRetryCount
                val backoffMs = TRANSIENT_RETRY_BACKOFF_MS.getOrElse(attempt - 1) { 2_000L }
                transientRetryJob?.cancel()
                transientRetryJob = serviceScope.launch {
                    delay(backoffMs)
                    val activePlayer = player ?: return@launch
                    if (activePlayer !== currentPlayer) return@launch
                    if (activePlayer.currentMediaItem?.mediaId != currentItemId) return@launch
                    activePlayer.prepare()
                    activePlayer.play()
                }
                return
            }
            if (isOfflineOrNetworkFailure(error) || core.isOfflineOnly()) {
                skipToNextCachedTrack(currentPlayer, core)
            }
        }
    }

    private fun handleTrackTransition(
        currentPlayer: ExoPlayer,
        mediaItem: MediaItem?,
        reason: Int = Player.MEDIA_ITEM_TRANSITION_REASON_AUTO,
    ) {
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

        resetTransientRetryState()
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
            isPendingDiscovery = baseContext.isPendingDiscovery,
        )

        val resolvedOfflineCached = dataSourceFactory?.isPinnedLocalFile(baseContext.trackId)
            ?: (extras?.getBoolean(AutoBrowseTree.EXTRA_IS_OFFLINE_CACHED, false) ?: false)

        repository.updateActiveTrack(
            trackId = baseContext.trackId,
            title = mediaItem.mediaMetadata.title?.toString().orEmpty(),
            artist = mediaItem.mediaMetadata.artist?.toString().orEmpty(),
            album = extras?.getString(AutoBrowseTree.EXTRA_RAW_ALBUM_NAME)
                ?: mediaItem.mediaMetadata.albumTitle?.toString().orEmpty(),
            coverArtId = extras?.getString(AutoBrowseTree.EXTRA_COVER_ART_ID),
            durationMs = durationMs,
            queueTrackIds = queueIds,
            currentIndex = currentIdx,
            isPendingDiscovery = baseContext.isPendingDiscovery,
            isStarred = baseContext.isStarred,
            userRating = baseContext.userRating,
            isOfflineCached = resolvedOfflineCached,
            sourceLabel = extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL),
            queueTrackMetas = queueMetas,
            shuffleOrder = activeShuffleOrder,
        )

        maybeTriggerEndlessRefill(currentPlayer, autoResumeIfEnded = false)

        val core = coreOrNull() ?: return
        val sourceLabel = extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL)
            ?: repository.playbackState.value.sourceLabel
        val positionMs = effectivePositionMs(currentPlayer)
        val isPlaying = currentPlayer.isPlaying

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

        trackRefreshJob = serviceScope.launch(Dispatchers.IO) {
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
                    if (trackContextGeneration == expectedGeneration &&
                        currentTrackContext?.trackId == refreshedContext.trackId
                    ) {
                        currentTrackContext = refreshedContext
                        if (freshRg != null) {
                            currentTrackReplayGain = freshRg
                            updateReplayGainTarget(player)
                        }
                        if (refreshedContext.isPendingDiscovery) {
                            scrobbleTracker.markPendingDiscovery(refreshedContext.trackId)
                        }
                        repository.updateTrackContext(refreshedContext)
                        publishControllerCustomLayouts(
                            trackContext = refreshedContext,
                            secondaryAction = repository.playbackState.value.librarySecondaryAction,
                        )
                    }
                }
            }

            runCatching {
                PlaybackSessionStore.saveSession(
                    core = core,
                    queueTrackIds = queueIds,
                    currentIndex = currentIdx,
                    positionMs = positionMs,
                    isPlaying = isPlaying,
                    sourceLabel = sourceLabel,
                )
            }

            if (!core.isOfflineOnly()) {
                if (upcomingCoverArtIds.isNotEmpty()) {
                    prefetchCoverArtAsync(core, upcomingCoverArtIds)
                }
                if (prefetchQueueIds.isNotEmpty()) {
                    val isWifi = networkQualityMonitor?.isUnmetered?.value
                        ?: OfflineSyncWorker.isUnmeteredConnection(applicationContext)
                    val effectiveQuality = resolveEffectiveAudioQuality(
                        profileKey = repository.playbackState.value.qualityProfileKey,
                        isUnmetered = isWifi,
                    )
                    runCatching {
                        core.prefetchQueue(
                            queueTrackIds = prefetchQueueIds,
                            currentIndex = prefetchCursorIdx.toUInt(),
                            profile = effectiveQuality,
                            isWifi = isWifi,
                        )
                    }
                }
            }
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
                val durMs = currentPlayer.duration.takeIf { it > 0L }
                    ?: currentState.durationMs
                lastActivePositionMs = posMs
                if (durMs > 0L) lastActiveTrackDurationMs = durMs

                val reportedPosMs = if (currentState.isSeekPending) {
                    currentState.positionMs
                } else {
                    posMs
                }
                repository.updatePlaybackStatus(
                    isPlaying = currentPlayer.isPlaying,
                    isBuffering = currentPlayer.playbackState == Player.STATE_BUFFERING,
                    positionMs = reportedPosMs,
                    durationMs = durMs,
                    bufferedPositionMs = bufferedMs,
                    isCurrentItemSeekable = currentPlayer.isCurrentMediaItemSeekable,
                    playWhenReady = currentPlayer.playWhenReady,
                )

                scrobbleTracker.onTick(
                    isPlaying = currentPlayer.isPlaying,
                    durationMs = durMs,
                )?.let { event ->
                    dispatchScrobbleEvent(event)
                }

                delay(PROGRESS_POLL_INTERVAL_MS)
            }
        }
    }

    private fun setStreamBaseOffset(offsetMs: Long) {
        val clamped = offsetMs.coerceAtLeast(0L)
        streamBaseOffsetMs = clamped
        repository.setStreamBaseOffsetMs(clamped)
    }

    private fun clearStreamBaseOffset(trackId: String? = null) {
        if (trackId != null) {
            dataSourceFactory?.clearTimeOffsetOverride(trackId)
        } else {
            dataSourceFactory?.clearAllTimeOffsetOverrides()
        }
        setStreamBaseOffset(0L)
    }

    /**
     * If a non-seekable `timeOffset` reload resolved into a seekable source (for example because
     * background prefetch promoted the active track into the offline `LocalFile` cache), clear the
     * `timeOffset` base offset and perform a real local seek to `targetMs` so playback position
     * stays accurate instead of playing from `0:00` with a permanent offset bias.
     */
    private fun reconcileSeekableOffsetPromotion(expectedTrackId: String? = null): Long? {
        val currentPlayer = player ?: return null
        if (streamBaseOffsetMs <= 0L) return null
        val activeTrackId = currentPlayer.currentMediaItem
            ?.let { AutoBrowseTree.resolveTrackId(it) }
            ?.takeIf { it.isNotBlank() }
            ?: return null
        if (expectedTrackId != null && expectedTrackId != activeTrackId) return null
        if (expectedTrackId == null && !currentPlayer.isCurrentMediaItemSeekable) return null

        val targetMs = streamBaseOffsetMs
        isReloadingForTimeOffset = false
        clearStreamBaseOffset(activeTrackId)
        val curIdx = currentPlayer.currentMediaItemIndex
        if (curIdx != C.INDEX_UNSET) {
            currentPlayer.seekTo(curIdx, targetMs)
        }

        val durMs = currentPlayer.duration.takeIf { it > 0L }
            ?: repository.playbackState.value.durationMs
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
        return targetMs
    }

    private fun effectivePositionMs(currentPlayer: ExoPlayer): Long =
        (currentPlayer.currentPosition.coerceAtLeast(0L) + streamBaseOffsetMs).coerceAtLeast(0L)

    private fun effectiveBufferedPositionMs(currentPlayer: ExoPlayer): Long =
        (currentPlayer.bufferedPosition.coerceAtLeast(0L) + streamBaseOffsetMs).coerceAtLeast(0L)

    private fun handleSeekNonSeekableStream(
        args: Bundle,
        commandExtras: Bundle,
    ): SessionResult {
        val currentPlayer = player ?: return SessionResult(SessionError.ERROR_INVALID_STATE)
        val curIdx = currentPlayer.currentMediaItemIndex
        val currentItem = currentPlayer.currentMediaItem
        if (curIdx == C.INDEX_UNSET || curIdx !in 0 until currentPlayer.mediaItemCount || currentItem == null) {
            return SessionResult(SessionError.ERROR_INVALID_STATE)
        }
        val trackId = AutoBrowseTree.resolveTrackId(currentItem)
        if (trackId.isBlank()) {
            return SessionResult(SessionError.ERROR_BAD_VALUE)
        }
        val rawTargetMs = when {
            args.containsKey(EXTRA_SEEK_TARGET_MS) -> args.getLong(EXTRA_SEEK_TARGET_MS, 0L)
            commandExtras.containsKey(EXTRA_SEEK_TARGET_MS) -> commandExtras.getLong(EXTRA_SEEK_TARGET_MS, 0L)
            else -> 0L
        }
        val durMs = currentItem.mediaMetadata.durationMs
            ?.takeIf { it > 0L }
            ?: currentPlayer.duration.takeIf { it > 0L }
            ?: repository.playbackState.value.durationMs
        val clampedMs = if (durMs > 1_000L) {
            rawTargetMs.coerceIn(0L, durMs - 1_000L)
        } else {
            rawTargetMs.coerceAtLeast(0L)
        }
        val targetSecs = (clampedMs / 1_000L).toInt()
        val alignedOffsetMs = targetSecs * 1_000L

        val wasPlayWhenReady = currentPlayer.playWhenReady
        isReloadingForTimeOffset = true
        try {
            setStreamBaseOffset(alignedOffsetMs)
            if (targetSecs > 0) {
                dataSourceFactory?.setTimeOffsetOverride(trackId, targetSecs)
            } else {
                dataSourceFactory?.clearTimeOffsetOverride(trackId)
            }
            // Stop first so ExoPlayer tears down the non-seekable MediaPeriod and back-buffer
            // and re-opens SoulbeetDataSource at position 0 with the requested timeOffset.
            currentPlayer.stop()
            currentPlayer.seekTo(curIdx, 0L)
            currentPlayer.prepare()
            currentPlayer.playWhenReady = wasPlayWhenReady
        } finally {
            isReloadingForTimeOffset = false
        }

        lastActivePositionMs = alignedOffsetMs
        repository.updatePlaybackStatus(
            isPlaying = currentPlayer.isPlaying,
            isBuffering = true,
            positionMs = alignedOffsetMs,
            durationMs = durMs,
            bufferedPositionMs = alignedOffsetMs,
            isSeekPending = true,
            isCurrentItemSeekable = currentPlayer.isCurrentMediaItemSeekable,
            playWhenReady = wasPlayWhenReady,
        )
        return SessionResult(SessionResult.RESULT_SUCCESS)
    }

    private fun dispatchScrobbleEvent(event: ScrobbleEvent) {
        val activeCtx = currentTrackContext
        if (activeCtx?.trackId == event.songId && activeCtx.isPendingDiscovery) return
        val core = coreOrNull() ?: return
        serviceScope.launch(Dispatchers.IO) {
            runCatching {
                core.enqueueMutation(event.toOutboxMutation())
                SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(applicationContext)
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

    private fun publishControllerCustomLayouts(
        trackContext: TrackActionContext?,
        secondaryAction: LibrarySecondaryAction,
    ) {
        val session = mediaLibrarySession ?: return
        val autoLayout = AutoCustomActions.buildCustomLayout(
            trackContext = trackContext,
            secondaryLibraryAction = secondaryAction,
        )
        val notificationLayout = NotificationCustomLayout.buildNotificationCustomLayout(
            trackContext = trackContext,
            secondaryLibraryAction = secondaryAction,
        )
        session.setCustomLayout(notificationLayout)
        for (controller in session.connectedControllers) {
            val layout = if (NotificationCustomLayout.isAndroidAutoController(session, controller)) {
                autoLayout
            } else {
                notificationLayout
            }
            runCatching { session.setCustomLayout(controller, layout) }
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

    private fun collectEndlessRawIndices(currentPlayer: ExoPlayer): Set<Int> {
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

    private fun applyCustomShuffleOrder(currentPlayer: ExoPlayer, order: IntArray) {
        lastShuffleOrder = order
        isApplyingCustomShuffleOrder = true
        try {
            currentPlayer.setShuffleOrder(DefaultShuffleOrder(order, Random.nextLong()))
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
        currentPlayer: ExoPlayer,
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
                if (items.isEmpty()) return SessionResult(SessionError.ERROR_BAD_VALUE)
                isMutatingEndlessTail = true
                try {
                    if (currentPlayer.mediaItemCount == 0) {
                        currentPlayer.setMediaItems(items, 0, 0L)
                        if (currentPlayer.shuffleModeEnabled) {
                            val order = ShuffleOrderHelper.buildFreshShuffleOrder(
                                count = items.size,
                                currentIndex = 0,
                                endlessIndices = collectEndlessRawIndices(currentPlayer),
                            )
                            applyCustomShuffleOrder(currentPlayer, order)
                        }
                        currentPlayer.prepare()
                    } else {
                        val curIdx = currentPlayer.currentMediaItemIndex
                        val insertAt = (curIdx + 1).coerceIn(0, currentPlayer.mediaItemCount)
                        val oldOrder = if (currentPlayer.shuffleModeEnabled) {
                            ShuffleOrderHelper.extractShuffleOrder(currentPlayer)
                        } else {
                            null
                        }
                        currentPlayer.addMediaItems(insertAt, items)
                        if (oldOrder != null && currentPlayer.shuffleModeEnabled) {
                            val newOrder = ShuffleOrderHelper.insertAfterCurrent(
                                oldOrder = oldOrder,
                                insertRawIndex = insertAt,
                                insertCount = items.size,
                                currentRawIndex = curIdx,
                            )
                            applyCustomShuffleOrder(currentPlayer, newOrder)
                        }
                    }
                    syncRepositoryQueueFromPlayer(currentPlayer)
                } finally {
                    isMutatingEndlessTail = false
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_ENQUEUE_LAST -> {
                val items = resolveBundledItems(extractMediaItemsFromBundle(args, commandExtras), core)
                if (items.isEmpty()) return SessionResult(SessionError.ERROR_BAD_VALUE)
                isMutatingEndlessTail = true
                try {
                    if (currentPlayer.mediaItemCount == 0) {
                        currentPlayer.setMediaItems(items, 0, 0L)
                        if (currentPlayer.shuffleModeEnabled) {
                            val order = ShuffleOrderHelper.buildFreshShuffleOrder(
                                count = items.size,
                                currentIndex = 0,
                                endlessIndices = collectEndlessRawIndices(currentPlayer),
                            )
                            applyCustomShuffleOrder(currentPlayer, order)
                        }
                        currentPlayer.prepare()
                    } else {
                        val curIdx = currentPlayer.currentMediaItemIndex
                        val countBefore = currentPlayer.mediaItemCount
                        val searchStart = if (curIdx in 0 until countBefore) curIdx + 1 else 0
                        val firstLinearEndless = (searchStart until countBefore).firstOrNull { idx ->
                            AutoBrowseTree.isEndlessFromExtras(
                                currentPlayer.getMediaItemAt(idx).mediaMetadata.extras,
                            )
                        }
                        val insertAt = firstLinearEndless ?: countBefore
                        val oldOrder = if (currentPlayer.shuffleModeEnabled) {
                            ShuffleOrderHelper.extractShuffleOrder(currentPlayer)
                        } else {
                            null
                        }
                        currentPlayer.addMediaItems(insertAt, items)
                        if (oldOrder != null && currentPlayer.shuffleModeEnabled) {
                            val newOrder = ShuffleOrderHelper.insertBeforeEndless(
                                oldOrder = oldOrder,
                                insertRawIndex = insertAt,
                                insertCount = items.size,
                                currentRawIndex = curIdx,
                                isEndlessAtNewRaw = { rawIdx ->
                                    rawIdx in 0 until currentPlayer.mediaItemCount &&
                                        AutoBrowseTree.isEndlessFromExtras(
                                            currentPlayer.getMediaItemAt(rawIdx).mediaMetadata.extras,
                                        )
                                },
                            )
                            applyCustomShuffleOrder(currentPlayer, newOrder)
                        }
                    }
                    syncRepositoryQueueFromPlayer(currentPlayer)
                } finally {
                    isMutatingEndlessTail = false
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            AutoCustomActions.ACTION_REPLACE_UPCOMING -> {
                val items = resolveBundledItems(extractMediaItemsFromBundle(args, commandExtras), core)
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
                    syncRepositoryQueueFromPlayer(currentPlayer)
                } finally {
                    isMutatingEndlessTail = false
                }
                SessionResult(SessionResult.RESULT_SUCCESS)
            }

            else -> SessionResult(SessionError.ERROR_NOT_SUPPORTED)
        }
    }

    private suspend fun loadEndlessSettingsFromCore(core: CoreClient) {
        val settings = withContext(Dispatchers.IO) {
            runCatching { core.getEndlessSettings() }.getOrNull()
        }
        if (settings != null && !endlessSettingsLoaded) {
            endlessEnabled = settings.enabled
            endlessFeel = settings.feel
            endlessBatchSize = settings.batchSize.toInt().coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
            endlessTriggerRemaining = settings.triggerRemaining.toInt().coerceIn(
                MIN_ENDLESS_TRIGGER_REMAINING,
                MAX_ENDLESS_TRIGGER_REMAINING,
            )
            endlessIncludeDiscovery = settings.includeDiscovery
            repository.updateEndlessSettings(
                enabled = endlessEnabled,
                feel = endlessFeelToKey(endlessFeel),
                batchSize = endlessBatchSize,
                triggerRemaining = endlessTriggerRemaining,
                includeDiscovery = endlessIncludeDiscovery,
            )
        }
        endlessSettingsLoaded = true
        val activePlayer = player
        if (activePlayer != null && activePlayer.mediaItemCount > 0) {
            maybeTriggerEndlessRefill(
                currentPlayer = activePlayer,
                autoResumeIfEnded = activePlayer.playbackState == Player.STATE_ENDED,
            )
        }
    }

    private fun persistEndlessSettingsAsync(core: CoreClient?) {
        if (core == null) return
        val snapshot = FfiEndlessSettings(
            enabled = endlessEnabled,
            feel = endlessFeel,
            batchSize = endlessBatchSize.coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE).toUInt(),
            triggerRemaining = endlessTriggerRemaining.coerceIn(
                MIN_ENDLESS_TRIGGER_REMAINING,
                MAX_ENDLESS_TRIGGER_REMAINING,
            ).toUInt(),
            includeDiscovery = endlessIncludeDiscovery,
        )
        serviceScope.launch(Dispatchers.IO) {
            runCatching { core.updateEndlessSettings(snapshot) }
        }
    }

    private fun cancelEndlessJob() {
        endlessJob?.cancel()
        endlessJob = null
        repository.updateEndlessLoading(false)
    }

    private fun stripUnplayedEndlessItems(currentPlayer: ExoPlayer) {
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
                repository.updateEndlessEnabled(enabled)
                persistEndlessSettingsAsync(core)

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
                repository.updateEndlessFeel(endlessFeelToKey(parsedFeel))
                persistEndlessSettingsAsync(core)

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
        currentPlayer: ExoPlayer,
        autoResumeIfEnded: Boolean,
        forceBypassCooldown: Boolean = false,
    ) {
        if (!endlessEnabled) return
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
                if (!endlessSettingsLoaded) {
                    loadEndlessSettingsFromCore(core)
                    if (!endlessEnabled || queueGeneration.get() != expectedGen) return@launch
                }

                val requestedFeel = endlessFeel
                val requestedCount = endlessBatchSize
                    .coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
                    .toUInt()
                val requestedIncludeDiscovery = endlessIncludeDiscovery

                val request = FfiEndlessRequest(
                    recentPlayedIds = playedSnapshot,
                    recentSkippedIds = skippedSnapshot,
                    excludeSongIds = excludeIds,
                    feel = requestedFeel,
                    count = requestedCount,
                    includeDiscovery = requestedIncludeDiscovery,
                )
                val response = withContext(Dispatchers.IO) {
                    runCatching { core.endlessNext(request) }.getOrNull()
                }
                if (queueGeneration.get() != expectedGen || !endlessEnabled) return@launch
                val activePlayer = player ?: return@launch
                if (activePlayer !== currentPlayer || activePlayer.repeatMode != Player.REPEAT_MODE_OFF) return@launch
                if (repository.playbackState.value.isRemoteControlling) return@launch

                val existingIds = extractQueueTrackIds(activePlayer).toHashSet()
                val pendingDropsNow = repository.pendingDropTrackIds.value
                val freshTracks = EndlessQueueHelper.filterFreshEndlessTracks(
                    tracks = response?.tracks.orEmpty(),
                    existingQueueIds = existingIds,
                    pendingDropTrackIds = pendingDropsNow,
                )
                if (freshTracks.isEmpty()) {
                    consecutiveEndlessFailures++
                    lastEndlessFailureMs = System.currentTimeMillis()
                    return@launch
                }

                val newItems = withContext(Dispatchers.IO) {
                    mapEndlessTracksToMediaItems(
                        core = core,
                        tracks = freshTracks,
                        isEndless = true,
                        sourceLabelOverride = "Endless",
                    )
                }.filterNot { item ->
                    AutoBrowseTree.resolveTrackId(item) in repository.pendingDropTrackIds.value
                }
                if (queueGeneration.get() != expectedGen || !endlessEnabled) return@launch
                val playerNow = player ?: return@launch
                if (playerNow !== currentPlayer || playerNow.repeatMode != Player.REPEAT_MODE_OFF) return@launch
                if (repository.playbackState.value.isRemoteControlling) return@launch
                if (newItems.isEmpty()) {
                    consecutiveEndlessFailures++
                    lastEndlessFailureMs = System.currentTimeMillis()
                    return@launch
                }

                val insertStartIndex = playerNow.mediaItemCount
                val wasEnded = playerNow.playbackState == Player.STATE_ENDED
                val shouldResume = (autoResumeIfEnded || pendingAutoResumeOnEndlessAppend) && wasEnded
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
                    playerNow.play()
                }
            } finally {
                repository.updateEndlessLoading(false)
            }
        }
    }

    private suspend fun mapEndlessTracksToMediaItems(
        core: CoreClient,
        tracks: List<FfiEndlessTrack>,
        isEndless: Boolean,
        sourceLabelOverride: String? = null,
    ): List<MediaItem> {
        if (tracks.isEmpty()) return emptyList()
        val ids = tracks.map { it.songId }
        val offlineIds = runCatching {
            core.listOfflineTracks().mapTo(HashSet()) { it.trackId }
        }.getOrDefault(emptySet())
        val localById = runCatching { core.getTracksByIds(ids) }
            .getOrDefault(emptyList())
            .associateBy { it.id }

        return tracks.map { et ->
            val track = localById[et.songId] ?: AutoBrowseTree.endlessTrackToFfiTrack(et)
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabelOverride,
                isArtCached = AutoBrowseTree.isArtLocallyCached(core, track.coverArtId),
                isEndless = isEndless,
                reasonLabel = et.reasonLabel.takeIf { it.isNotBlank() },
            )
        }
    }

    private suspend fun startArtistRadioForTrack(core: CoreClient, seedTrackId: String): Boolean {
        val myGen = radioRequestGeneration.incrementAndGet()
        val (seedMediaItem, radioItems) = withContext(Dispatchers.IO) {
            val seedTrack = runCatching { core.getTrack(seedTrackId) }.getOrNull()
            val seedArtist = seedTrack?.artistName?.takeIf { it.isNotBlank() }
                ?: repository.playbackState.value.artist.takeIf { it.isNotBlank() }
            val radioLabel = seedTrack?.title?.takeIf { it.isNotBlank() }?.let { "$it Radio" }
                ?: seedArtist?.let { "$it Radio" }
                ?: "Track Radio"

            val radioTracks = runCatching {
                core.startRadio(
                    seedSongId = seedTrackId,
                    seedArtist = seedArtist,
                    limit = UNIFIED_RADIO_LIMIT,
                )
            }.getOrDefault(emptyList())
                .filterNot { it.songId == seedTrackId }

            if (radioTracks.isEmpty()) return@withContext null to emptyList<MediaItem>()

            val seedItem = seedTrack?.let { track ->
                val isCached = runCatching {
                    core.listOfflineTracks().any { it.trackId == track.id }
                }.getOrDefault(false)
                AutoBrowseTree.mapTrack(
                    track = track,
                    artAuthority = artAuthority,
                    isOfflineCached = isCached,
                    mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                    sourceLabel = radioLabel,
                    isArtCached = AutoBrowseTree.isArtLocallyCached(core, track.coverArtId),
                    isAlbumContext = false,
                )
            }
            val mappedRadio = mapEndlessTracksToMediaItems(
                core = core,
                tracks = radioTracks,
                isEndless = false,
                sourceLabelOverride = radioLabel,
            )
            seedItem to mappedRadio
        }
        if (radioItems.isEmpty() || radioRequestGeneration.get() != myGen) return false

        return withContext(Dispatchers.Main.immediate) {
            if (radioRequestGeneration.get() != myGen) return@withContext false
            val currentPlayer = player ?: return@withContext false
            val hasItems = currentPlayer.mediaItemCount > 0
            val curIdx = currentPlayer.currentMediaItemIndex
            val activeTrackId = currentPlayer.currentMediaItem?.let { AutoBrowseTree.resolveTrackId(it) }
            if (hasItems && activeTrackId != seedTrackId) {
                return@withContext false
            }
            if (hasItems && curIdx !in 0 until currentPlayer.mediaItemCount) {
                return@withContext false
            }

            queueGeneration.incrementAndGet()
            cancelEndlessJob()
            pendingAutoResumeOnEndlessAppend = false
            consecutiveEndlessFailures = 0
            lastEndlessFailureMs = 0L
            currentTrackIsAlbumContext = false
            updateReplayGainTarget(currentPlayer)

            isMutatingEndlessTail = true
            try {
                if (hasItems) {
                    val wasEnded = currentPlayer.playbackState == Player.STATE_ENDED
                    replaceUpcomingItemsOnPlayer(currentPlayer, radioItems)
                    if (wasEnded && currentPlayer.nextMediaItemIndex != C.INDEX_UNSET) {
                        currentPlayer.seekTo(currentPlayer.nextMediaItemIndex, C.TIME_UNSET)
                        currentPlayer.prepare()
                        currentPlayer.play()
                    }
                } else {
                    val fullQueue = if (seedMediaItem != null) {
                        listOf(seedMediaItem) + radioItems
                    } else {
                        radioItems
                    }
                    currentPlayer.setMediaItems(fullQueue, 0, 0L)
                    if (currentPlayer.shuffleModeEnabled) {
                        applyCustomShuffleOrder(currentPlayer, IntArray(fullQueue.size) { it })
                    }
                    currentPlayer.prepare()
                    currentPlayer.play()
                }
                syncRepositoryQueueFromPlayer(currentPlayer)
            } finally {
                isMutatingEndlessTail = false
            }
            true
        }
    }

    private fun skipToNextCachedTrack(currentPlayer: ExoPlayer, core: CoreClient) {
        val currentIdx = currentPlayer.currentMediaItemIndex
        val total = currentPlayer.mediaItemCount
        if (currentIdx + 1 >= total) return

        val queueIds = extractQueueTrackIds(currentPlayer)
        serviceScope.launch(Dispatchers.IO) {
            val offlineIds = runCatching {
                core.listOfflineTracks().mapTo(HashSet()) { it.trackId }
            }.getOrDefault(emptySet())

            val nextCachedIndex = ((currentIdx + 1) until queueIds.size)
                .firstOrNull { offlineIds.contains(queueIds[it]) }
                ?: return@launch
            val expectedTrackId = queueIds[nextCachedIndex]

            withContext(Dispatchers.Main.immediate) {
                val activePlayer = player ?: return@withContext
                if (activePlayer !== currentPlayer) return@withContext
                if (nextCachedIndex >= activePlayer.mediaItemCount) return@withContext
                if (extractQueueTrackIds(activePlayer).getOrNull(nextCachedIndex) != expectedTrackId) {
                    return@withContext
                }
                activePlayer.seekTo(nextCachedIndex, 0L)
                activePlayer.prepare()
                activePlayer.play()
            }
        }
    }

    private fun resetTransientRetryState() {
        transientRetryJob?.cancel()
        transientRetryJob = null
        transientRetryCount = 0
        transientRetryMediaId = null
    }

    private fun isDeviceOnline(): Boolean = runCatching {
        val cm = applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return@runCatching true
        val network = cm.activeNetwork ?: return@runCatching false
        val caps = cm.getNetworkCapabilities(network) ?: return@runCatching false
        caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
    }.getOrDefault(true)

    private fun isTransientNetworkOrIoError(error: PlaybackException): Boolean {
        if (error.cause is OfflineTrackUnavailableException) return false
        if (error.errorCode == PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS) {
            val httpCause = error.cause as? HttpDataSource.InvalidResponseCodeException
            return httpCause != null && httpCause.responseCode in setOf(502, 503, 504)
        }
        return error.errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_UNSPECIFIED ||
            error.errorCode == PlaybackException.ERROR_CODE_TIMEOUT
    }

    private fun isOfflineOrNetworkFailure(error: PlaybackException): Boolean =
        error.cause is OfflineTrackUnavailableException ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_UNSPECIFIED ||
            error.errorCode == PlaybackException.ERROR_CODE_TIMEOUT

    private data class SessionSnapshot(
        val queueTrackIds: List<String>,
        val currentIndex: Int,
        val positionMs: Long,
        val isPlaying: Boolean,
        val sourceLabel: String?,
    )

    private fun captureSessionSnapshot(currentPlayer: ExoPlayer?): SessionSnapshot? {
        if (currentPlayer == null) return null
        val queueIds = extractQueueTrackIds(currentPlayer)
        if (queueIds.isEmpty()) return null
        return SessionSnapshot(
            queueTrackIds = queueIds,
            currentIndex = currentPlayer.currentMediaItemIndex.coerceAtLeast(0),
            positionMs = effectivePositionMs(currentPlayer),
            isPlaying = currentPlayer.isPlaying,
            sourceLabel = repository.playbackState.value.sourceLabel,
        )
    }

    private fun extractQueueTrackIds(currentPlayer: ExoPlayer): List<String> {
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

    private fun extractQueueTrackMetas(currentPlayer: ExoPlayer): List<QueueTrackMeta> {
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
                        isEndless = AutoBrowseTree.isEndlessFromExtras(extras),
                        reasonLabel = AutoBrowseTree.reasonLabelFromExtras(extras),
                    ),
                )
            }
        }
        return metas
    }

    private fun syncRepositoryQueueFromPlayer(currentPlayer: ExoPlayer) {
        val queueMetas = extractQueueTrackMetas(currentPlayer)
        val queueIds = queueMetas.map { it.trackId }
        val currentIdx = currentPlayer.currentMediaItemIndex.coerceAtLeast(0)
        val shuffleOrder = if (currentPlayer.shuffleModeEnabled) {
            ShuffleOrderHelper.extractShuffleOrder(currentPlayer).toList()
        } else {
            emptyList()
        }
        repository.updateQueue(queueIds, currentIdx, queueMetas, shuffleOrder)
    }

    companion object {
        const val ACTION_SEEK_NON_SEEKABLE_STREAM: String = "org.soulbeet.media.SEEK_NON_SEEKABLE_STREAM"
        const val EXTRA_SEEK_TARGET_MS: String = "target_ms"
        private const val BACK_BUFFER_DURATION_MS: Int = 30_000
        private const val UNIFIED_RADIO_LIMIT: UInt = 20u
        private const val PROGRESS_POLL_INTERVAL_MS: Long = 1_000L
        private const val DETACHED_SAVE_TIMEOUT_MS: Long = 2_000L
        private const val TASK_REMOVED_SAVE_TIMEOUT_MS: Long = 1_500L
        private const val MAX_TRANSIENT_PLAYBACK_RETRIES: Int = 2
        private val TRANSIENT_RETRY_BACKOFF_MS: LongArray = longArrayOf(1_000L, 2_000L)
        private const val MAX_COVER_ART_PREFETCH_BATCH: Int = 24
        private const val COVER_ART_PREFETCH_CONCURRENCY: Int = 2
        private const val COVER_ART_PREFETCH_SIZE_PX: UInt = 512u
        private const val PREFETCH_NOTIFY_COOLDOWN_MS: Long = 3_000L

        /**
         * Persists an immutable [SessionSnapshot] inside a detached short-lived IO scope so
         * `onDestroy()` / `onTaskRemoved()` cancellation never aborts the final SQLite write and
         * neither the Service nor ExoPlayer is retained by the coroutine.
         */
        private fun persistSessionDetached(core: CoreClient?, snapshot: SessionSnapshot?) {
            if (core == null || snapshot == null) return
            val detachedScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
            detachedScope.launch {
                try {
                    withTimeout(DETACHED_SAVE_TIMEOUT_MS) {
                        PlaybackSessionStore.saveSession(
                            core = core,
                            queueTrackIds = snapshot.queueTrackIds,
                            currentIndex = snapshot.currentIndex,
                            positionMs = snapshot.positionMs,
                            isPlaying = snapshot.isPlaying,
                            sourceLabel = snapshot.sourceLabel,
                        )
                    }
                } catch (_: Exception) {
                    // Best-effort final persistence during teardown.
                } finally {
                    detachedScope.cancel()
                }
            }
        }
    }
}
