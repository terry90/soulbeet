package org.soulbeet.app

import android.content.ComponentName
import android.content.Context
import android.os.Bundle
import android.os.Looper
import androidx.annotation.OptIn
import androidx.core.content.ContextCompat
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionResult
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.guava.await
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.QueueTrackMeta
import org.soulbeet.media.SoulbeetDataSourceFactory
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/**
 * Thin bridge connecting the Jetpack Compose UI to [SoulbeetMediaLibraryService] via Media3
 * [MediaController], ensuring phone playback and Android Auto share one single `ExoPlayer` and
 * queue state.
 *
 * Threading & lifecycle safety:
 * - Future listener executes strictly on the main looper via `ContextCompat.getMainExecutor`.
 * - Tracks [released] so a `release()` racing ahead of `MediaController` connection immediately
 *   releases the late-arriving controller without mutating state or leaking listeners.
 * - Live position ticker runs ONLY while `isPlaying == true` (zero idle battery drain).
 */
@OptIn(UnstableApi::class)
class MediaControllerBridge(
    private val context: Context,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val artAuthority: String = CoverArtContentProvider.authorityFor(context)

    @Volatile
    private var released: Boolean = false
    private var controllerFuture: ListenableFuture<MediaController>? = null
    private var controller: MediaController? = null
    private var positionTickerJob: Job? = null
    private val pendingActions = mutableListOf<(MediaController) -> Unit>()

    private val _isConnected = MutableStateFlow(false)
    val isConnected: StateFlow<Boolean> = _isConnected.asStateFlow()

    private val _playbackPositionMs = MutableStateFlow(0L)
    val playbackPositionMs: StateFlow<Long> = _playbackPositionMs.asStateFlow()

    private val _shuffleEnabled = MutableStateFlow(false)
    val shuffleEnabled: StateFlow<Boolean> = _shuffleEnabled.asStateFlow()

    private val _repeatMode = MutableStateFlow(Player.REPEAT_MODE_OFF)
    val repeatMode: StateFlow<Int> = _repeatMode.asStateFlow()

    private val _queueItems = MutableStateFlow<List<FfiConnectQueueItem>>(emptyList())
    val queueItems: StateFlow<List<FfiConnectQueueItem>> = _queueItems.asStateFlow()

    private val _queueTrackMetas = MutableStateFlow<List<QueueTrackMeta>>(emptyList())
    val queueTrackMetas: StateFlow<List<QueueTrackMeta>> = _queueTrackMetas.asStateFlow()

    private val _snapshotTriggerFlow = MutableSharedFlow<Unit>(extraBufferCapacity = 8)
    val snapshotTriggerFlow: SharedFlow<Unit> = _snapshotTriggerFlow.asSharedFlow()

    private fun extractQueueTrackMetas(active: MediaController): List<QueueTrackMeta> {
        val count = active.mediaItemCount
        if (count <= 0) return emptyList()
        return buildList(count) {
            for (i in 0 until count) {
                val item = active.getMediaItemAt(i)
                val songId = AutoBrowseTree.resolveTrackId(item)
                if (songId.isBlank()) continue
                val extras = item.mediaMetadata.extras
                add(
                    QueueTrackMeta(
                        trackId = songId,
                        isEndless = AutoBrowseTree.isEndlessFromExtras(extras),
                        reasonLabel = AutoBrowseTree.reasonLabelFromExtras(extras),
                    ),
                )
            }
        }
    }

    private fun syncQueueFlows(active: MediaController) {
        _queueItems.value = extractQueueItems(active)
        _queueTrackMetas.value = extractQueueTrackMetas(active)
    }

    private fun extractQueueItems(active: MediaController): List<FfiConnectQueueItem> {
        val count = active.mediaItemCount
        if (count <= 0) return emptyList()
        return buildList(count) {
            for (i in 0 until count) {
                val item = active.getMediaItemAt(i)
                val extras = item.mediaMetadata.extras
                val songId = AutoBrowseTree.resolveTrackId(item)
                if (songId.isBlank()) continue
                add(
                    FfiConnectQueueItem(
                        songId = songId,
                        title = item.mediaMetadata.title?.toString().orEmpty(),
                        artist = item.mediaMetadata.artist?.toString().orEmpty(),
                        album = extras?.getString(AutoBrowseTree.EXTRA_RAW_ALBUM_NAME)
                            ?: item.mediaMetadata.albumTitle?.toString().orEmpty(),
                        coverArtId = extras?.getString(AutoBrowseTree.EXTRA_COVER_ART_ID),
                        durationMs = (item.mediaMetadata.durationMs ?: 0L).coerceAtLeast(0L).toULong(),
                    ),
                )
            }
        }
    }

    private val playerListener = object : Player.Listener {
        override fun onIsPlayingChanged(isPlaying: Boolean) {
            val active = controller ?: return
            _playbackPositionMs.value = active.currentPosition.coerceAtLeast(0L)
            if (isPlaying) {
                startPositionTicker()
            } else {
                stopPositionTicker()
            }
            _snapshotTriggerFlow.tryEmit(Unit)
        }

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val active = controller ?: return
            _playbackPositionMs.value = active.currentPosition.coerceAtLeast(0L)
            syncQueueFlows(active)
            _snapshotTriggerFlow.tryEmit(Unit)
        }

        override fun onTimelineChanged(timeline: Timeline, reason: Int) {
            val active = controller ?: return
            syncQueueFlows(active)
            _snapshotTriggerFlow.tryEmit(Unit)
        }

        override fun onPositionDiscontinuity(
            oldPosition: Player.PositionInfo,
            newPosition: Player.PositionInfo,
            reason: Int,
        ) {
            _playbackPositionMs.value = newPosition.positionMs.coerceAtLeast(0L)
            if (reason == Player.DISCONTINUITY_REASON_SEEK ||
                reason == Player.DISCONTINUITY_REASON_SEEK_ADJUSTMENT
            ) {
                _snapshotTriggerFlow.tryEmit(Unit)
            }
        }

        override fun onShuffleModeEnabledChanged(shuffleModeEnabled: Boolean) {
            _shuffleEnabled.value = shuffleModeEnabled
            _snapshotTriggerFlow.tryEmit(Unit)
        }

        override fun onRepeatModeChanged(repeatMode: Int) {
            _repeatMode.value = repeatMode
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    private val controllerListener = object : MediaController.Listener {
        override fun onDisconnected(disconnectedController: MediaController) {
            if (controller === disconnectedController) {
                disconnectedController.removeListener(playerListener)
                controller = null
            }
            controllerFuture = null
            pendingActions.clear()
            stopPositionTicker()
            _isConnected.value = false
        }
    }

    fun connect() {
        if (Looper.myLooper() != Looper.getMainLooper()) {
            scope.launch { connect() }
            return
        }
        if (released || controllerFuture != null) return
        val token = SessionToken(
            context,
            ComponentName(context, SoulbeetMediaLibraryService::class.java),
        )
        val future = MediaController.Builder(context, token)
            .setListener(controllerListener)
            .buildAsync()
        controllerFuture = future
        future.addListener(
            {
                val bound = runCatching { future.get() }.getOrElse {
                    if (controllerFuture === future) {
                        controllerFuture = null
                    }
                    pendingActions.clear()
                    _isConnected.value = false
                    return@addListener
                }
                if (released || controllerFuture !== future) {
                    bound.release()
                    return@addListener
                }
                controller = bound
                bound.addListener(playerListener)
                _isConnected.value = true
                _shuffleEnabled.value = bound.shuffleModeEnabled
                _repeatMode.value = bound.repeatMode
                _playbackPositionMs.value = bound.currentPosition.coerceAtLeast(0L)
                syncQueueFlows(bound)
                if (bound.isPlaying) {
                    startPositionTicker()
                }
                if (pendingActions.isNotEmpty()) {
                    val queued = pendingActions.toList()
                    pendingActions.clear()
                    queued.forEach { it(bound) }
                }
            },
            ContextCompat.getMainExecutor(context),
        )
    }

    private fun withControllerOrQueue(action: (MediaController) -> Unit) {
        if (released) return
        if (Looper.myLooper() != Looper.getMainLooper()) {
            scope.launch { withControllerOrQueue(action) }
            return
        }
        val active = controller
        if (active != null) {
            action(active)
            return
        }
        if (pendingActions.size >= MAX_PENDING_ACTIONS) {
            pendingActions.removeAt(0)
        }
        pendingActions.add(action)
        if (controllerFuture == null) {
            connect()
        }
    }

    private fun mediaItemsToBundles(items: List<MediaItem>): ArrayList<Bundle> =
        ArrayList<Bundle>(items.size).apply {
            for (item in items) {
                add(item.toBundleIncludeLocalConfiguration())
            }
        }

    fun playTrack(
        track: FfiTrack,
        isOfflineCached: Boolean = false,
        sourceLabel: String? = null,
    ) {
        playQueue(
            tracks = listOf(track),
            startIndex = 0,
            offlineIds = if (isOfflineCached) setOf(track.id) else emptySet(),
            sourceLabel = sourceLabel,
        )
    }

    fun playQueue(
        tracks: List<FfiTrack>,
        startIndex: Int = 0,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
        shuffle: Boolean? = null,
        isAlbumContext: Boolean = false,
    ) {
        playQueueAtPosition(
            tracks = tracks,
            startIndex = startIndex,
            startPositionMs = 0L,
            autoPlay = true,
            offlineIds = offlineIds,
            sourceLabel = sourceLabel,
            shuffle = shuffle,
            isAlbumContext = isAlbumContext,
        )
    }

    fun playQueueAtPosition(
        tracks: List<FfiTrack>,
        startIndex: Int = 0,
        startPositionMs: Long = 0L,
        autoPlay: Boolean = true,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
        shuffle: Boolean? = null,
        repeatMode: Int? = null,
        isAlbumContext: Boolean = false,
    ) {
        if (tracks.isEmpty()) return
        val safeIdx = startIndex.coerceIn(0, tracks.lastIndex)
        val safePos = startPositionMs.coerceAtLeast(0L)
        val mediaItems = tracks.map { track ->
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabel,
                isAlbumContext = isAlbumContext,
            )
        }
        withControllerOrQueue { active ->
            if (shuffle == true) {
                val args = Bundle().apply {
                    putInt(AutoCustomActions.EXTRA_START_INDEX, safeIdx)
                    putInt(AutoCustomActions.EXTRA_EXPECTED_COUNT, mediaItems.size)
                }
                active.sendCustomCommand(AutoCustomActions.COMMAND_PREPARE_PINNED_SHUFFLE, args)
            }
            shuffle?.let {
                active.shuffleModeEnabled = it
                _shuffleEnabled.value = it
            }
            repeatMode?.let {
                active.repeatMode = it
                _repeatMode.value = it
            }
            active.setMediaItems(mediaItems, safeIdx, safePos)
            active.prepare()
            if (autoPlay) {
                active.play()
            } else {
                active.pause()
            }
            _playbackPositionMs.value = safePos
            syncQueueFlows(active)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun enqueueNext(
        tracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    ) {
        if (tracks.isEmpty()) return
        val mediaItems = tracks.map { track ->
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabel,
            )
        }
        val args = Bundle().apply {
            putParcelableArrayList(AutoCustomActions.EXTRA_MEDIA_ITEMS, mediaItemsToBundles(mediaItems))
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_ENQUEUE_NEXT, args)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun enqueueLast(
        tracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    ) {
        if (tracks.isEmpty()) return
        val mediaItems = tracks.map { track ->
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabel,
            )
        }
        val args = Bundle().apply {
            putParcelableArrayList(AutoCustomActions.EXTRA_MEDIA_ITEMS, mediaItemsToBundles(mediaItems))
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_ENQUEUE_LAST, args)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun replaceUpcoming(
        tracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    ) {
        if (tracks.isEmpty()) return
        val mediaItems = tracks.map { track ->
            AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabel,
            )
        }
        val args = Bundle().apply {
            putParcelableArrayList(AutoCustomActions.EXTRA_MEDIA_ITEMS, mediaItemsToBundles(mediaItems))
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_REPLACE_UPCOMING, args)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun playContainer(mediaId: String, title: String? = null) {
        val item = MediaItem.Builder()
            .setMediaId(mediaId)
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle(title)
                    .setIsPlayable(true)
                    .build(),
            )
            .build()
        withControllerOrQueue { active ->
            active.setMediaItem(item)
            active.prepare()
            active.play()
            _playbackPositionMs.value = 0L
        }
    }

    fun play() {
        withControllerOrQueue { active ->
            if (active.playbackState == Player.STATE_IDLE && active.mediaItemCount > 0) {
                active.prepare()
            }
            if (!active.isPlaying) {
                active.play()
            }
        }
    }

    fun pause() {
        withControllerOrQueue { active ->
            if (active.isPlaying || active.playWhenReady) {
                active.pause()
            }
        }
    }

    fun togglePlayPause() {
        withControllerOrQueue { active ->
            if (active.isPlaying) {
                active.pause()
            } else {
                if (active.playbackState == Player.STATE_IDLE && active.mediaItemCount > 0) {
                    active.prepare()
                }
                active.play()
            }
        }
    }

    fun skipNext() {
        withControllerOrQueue { active ->
            if (active.hasNextMediaItem()) {
                active.seekToNextMediaItem()
            } else {
                active.pause()
            }
        }
    }

    /**
     * Removes every occurrence of [trackId] from the active Media3 queue.
     * When [trackId] is currently playing, advances to the next queued item first (respecting
     * shuffle and repeat) before removing the dropped track, or pauses cleanly if it was the
     * final item in the queue.
     */
    fun removeTrackFromQueue(trackId: String) {
        if (trackId.isEmpty()) return
        withControllerOrQueue { active ->
            val wasCurrent = active.currentMediaItem?.let {
                AutoBrowseTree.resolveTrackId(it) == trackId
            } ?: false
            AutoBrowseTree.removeTrackFromQueue(active, trackId)
            if (wasCurrent) {
                _playbackPositionMs.value = 0L
            }
            syncQueueFlows(active)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    /**
     * Removes every non-current occurrence of [trackId] from the active Media3 queue without
     * interrupting or seeking the currently playing track (used for cross-device drops).
     */
    fun removeUpcomingTrackFromQueue(trackId: String) {
        if (trackId.isBlank()) return
        withControllerOrQueue { active ->
            val removed = AutoBrowseTree.removeUpcomingTrackFromQueue(active, trackId)
            if (removed > 0) {
                syncQueueFlows(active)
                _snapshotTriggerFlow.tryEmit(Unit)
            }
        }
    }

    fun skipPrevious() {
        withControllerOrQueue { active ->
            if (active.currentPosition > 3_000L) {
                active.seekTo(0L)
                _playbackPositionMs.value = 0L
                _snapshotTriggerFlow.tryEmit(Unit)
            } else if (active.hasPreviousMediaItem()) {
                active.seekToPreviousMediaItem()
            } else {
                active.seekTo(0L)
                _playbackPositionMs.value = 0L
                _snapshotTriggerFlow.tryEmit(Unit)
            }
        }
    }

    fun seekTo(positionMs: Long) {
        val clamped = positionMs.coerceAtLeast(0L)
        withControllerOrQueue { active ->
            active.seekTo(clamped)
            _playbackPositionMs.value = clamped
            val state = SoulbeetMediaRepository.shared.playbackState.value
            SoulbeetMediaRepository.shared.updatePlaybackStatus(
                isPlaying = state.isPlaying,
                isBuffering = state.isBuffering,
                positionMs = clamped,
                durationMs = state.durationMs,
            )
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun playQueueIndex(index: Int) {
        withControllerOrQueue { active ->
            if (index in 0 until active.mediaItemCount) {
                active.seekTo(index, 0L)
                active.play()
                _playbackPositionMs.value = 0L
                _snapshotTriggerFlow.tryEmit(Unit)
            }
        }
    }

    /**
     * Removes a single item from the active Media3 queue by its queue index.
     * When removing the currently playing item, advances cleanly to the next item if one exists.
     */
    fun removeQueueItemAt(index: Int) {
        withControllerOrQueue { active ->
            if (index !in 0 until active.mediaItemCount) return@withControllerOrQueue
            val curIdx = active.currentMediaItemIndex
            if (index == curIdx) {
                val nextIdx = active.nextMediaItemIndex
                val wasPlaying = active.playWhenReady || active.isPlaying
                if (active.mediaItemCount > 1 && nextIdx != C.INDEX_UNSET && nextIdx != curIdx) {
                    active.seekToNextMediaItem()
                    active.removeMediaItem(curIdx)
                    if (wasPlaying) {
                        if (active.playbackState == Player.STATE_IDLE) {
                            active.prepare()
                        }
                        active.play()
                    }
                } else if (active.mediaItemCount > 1) {
                    active.pause()
                    active.removeMediaItem(curIdx)
                } else {
                    active.pause()
                    active.removeMediaItem(curIdx)
                    SoulbeetMediaRepository.shared.clearActiveTrack()
                }
                _playbackPositionMs.value = 0L
            } else {
                active.removeMediaItem(index)
            }
            syncQueueFlows(active)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    /**
     * Reorders a single item in the active Media3 queue (linear index when unshuffled, shuffle
     * display position when shuffled) from [fromIndex] to [toIndex].
     * Automatically promotes an Endless item when moved up into the manual Up Next region.
     */
    fun moveQueueItem(fromIndex: Int, toIndex: Int) {
        if (fromIndex < 0 || toIndex < 0 || fromIndex == toIndex) return
        val args = Bundle().apply {
            putInt(AutoCustomActions.EXTRA_FROM_INDEX, fromIndex)
            putInt(AutoCustomActions.EXTRA_TO_INDEX, toIndex)
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_MOVE_QUEUE_ITEM, args)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun setEndlessEnabled(enabled: Boolean) {
        val args = Bundle().apply {
            putBoolean(AutoCustomActions.EXTRA_ENABLED, enabled)
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_SET_ENDLESS, args)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun setEndlessFeel(feel: String) {
        val args = Bundle().apply {
            putString(AutoCustomActions.EXTRA_FEEL, feel)
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_SET_ENDLESS_FEEL, args)
        }
    }

    fun refreshEndless() {
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_REFRESH_ENDLESS, Bundle.EMPTY)
        }
    }

    fun promoteEndlessItem(index: Int) {
        if (index < 0) return
        val args = Bundle().apply {
            putInt(AutoCustomActions.EXTRA_INDEX, index)
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_PROMOTE_ENDLESS_ITEM, args)
        }
    }

    /**
     * Stops playback and clears all queued items cleanly.
     */
    fun clearQueue() {
        stopAndClear()
        SoulbeetMediaRepository.shared.clearActiveTrack()
    }

    fun setShuffleEnabled(enabled: Boolean) {
        withControllerOrQueue { active ->
            active.shuffleModeEnabled = enabled
            _shuffleEnabled.value = enabled
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun toggleShuffle() {
        withControllerOrQueue { active ->
            val next = !active.shuffleModeEnabled
            active.shuffleModeEnabled = next
            _shuffleEnabled.value = next
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun setRepeatMode(mode: Int) {
        withControllerOrQueue { active ->
            active.repeatMode = mode
            _repeatMode.value = mode
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun cycleRepeatMode() {
        withControllerOrQueue { active ->
            val next = when (active.repeatMode) {
                Player.REPEAT_MODE_OFF -> Player.REPEAT_MODE_ALL
                Player.REPEAT_MODE_ALL -> Player.REPEAT_MODE_ONE
                else -> Player.REPEAT_MODE_OFF
            }
            active.repeatMode = next
            _repeatMode.value = next
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun stopAndClear() {
        if (Looper.myLooper() != Looper.getMainLooper()) {
            scope.launch { stopAndClear() }
            return
        }
        pendingActions.clear()
        stopPositionTicker()
        controller?.let { active ->
            active.stop()
            active.clearMediaItems()
        }
        _playbackPositionMs.value = 0L
        _queueItems.value = emptyList()
        _queueTrackMetas.value = emptyList()
        _snapshotTriggerFlow.tryEmit(Unit)
    }

    fun sendCustomAction(action: String): ListenableFuture<SessionResult>? {
        val active = controller ?: return null
        return active.sendCustomCommand(SessionCommand(action, Bundle.EMPTY), Bundle.EMPTY)
    }

    /**
     * Dispatches a MediaSession custom action and suspends until [SessionResult] completes.
     * Returns `true` if the session handled the command with `RESULT_SUCCESS`, or `false` if no
     * controller is connected or the command returned an error.
     */
    suspend fun sendCustomActionAndAwait(action: String): Boolean {
        val future = sendCustomAction(action) ?: return false
        return runCatching {
            future.await().resultCode == SessionResult.RESULT_SUCCESS
        }.getOrDefault(false)
    }

    fun release() {
        released = true
        pendingActions.clear()
        stopPositionTicker()
        controller?.removeListener(playerListener)
        controller = null
        controllerFuture?.let { MediaController.releaseFuture(it) }
        controllerFuture = null
        _isConnected.value = false
        scope.cancel()
    }

    private fun startPositionTicker() {
        if (positionTickerJob?.isActive == true) return
        positionTickerJob = scope.launch {
            while (isActive) {
                val active = controller ?: break
                if (!active.isPlaying) break
                _playbackPositionMs.value = active.currentPosition.coerceAtLeast(0L)
                delay(POSITION_TICK_MS)
            }
        }
    }

    private fun stopPositionTicker() {
        positionTickerJob?.cancel()
        positionTickerJob = null
    }

    companion object {
        private const val POSITION_TICK_MS: Long = 250L
        private const val MAX_PENDING_ACTIONS: Int = 16
    }
}
