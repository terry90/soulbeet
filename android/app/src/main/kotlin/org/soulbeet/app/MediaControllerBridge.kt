package org.soulbeet.app

import android.content.ComponentName
import android.content.Context
import android.os.Bundle
import android.os.Looper
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.core.content.ContextCompat
import androidx.media3.common.C
import androidx.media3.common.DeviceInfo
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
import kotlinx.coroutines.CancellationException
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
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.soulbeet.app.data.QueueCuts
import org.soulbeet.app.data.TakenByOthers
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.connectRowToRemove
import org.soulbeet.media.PlaybackContinuation
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.QueueTrackMeta
import org.soulbeet.media.SoulbeetDataSourceFactory
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.abs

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
) : QueueCuts {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val artAuthority: String = CoverArtContentProvider.authorityFor(context)

    @Volatile
    private var released: Boolean = false
    private var controllerFuture: ListenableFuture<MediaController>? = null
    private var controller: MediaController? = null
    private var positionTickerJob: Job? = null
    private var pendingSeekTimeoutJob: Job? = null
    private val pendingActions = mutableListOf<(MediaController) -> Unit>()
    private val enqueueDispatchMutex = Mutex()
    private val queueResetGeneration = AtomicLong(0L)

    private var pendingSeekTargetMs: Long? = null
    private var pendingSeekTrackId: String? = null
    private var pendingSeekDispatchedAtMs: Long = 0L
    private var pendingSeekReadyAtMs: Long = 0L
    private var deferredSeekOnSeekable: Boolean = false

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

    /**
     * Told when a screen of this app or another device decides what this phone plays, or changes
     * its queue. The service tells [SoulbeetMediaRepository.onMusicChosen] about everybody else.
     */
    @Volatile
    var onMusicChosen: (() -> Unit)? = null

    /** Told when somebody moves to another place in the song, or a member controls it. */
    var onTouched: (() -> Unit)? = null

    /** What a preview does to the music. It is no choice of the listener, so [onMusicChosen] is not told. */
    internal val clipMusic = object : ClipMusic {
        override val isUnderWay: Boolean get() = controller?.let(::isPlayingOrStarting) == true
        override var clip by SoulbeetMediaRepository.shared.clip::value
        private val isOnSpeaker get() = SoulbeetMediaRepository.shared.playbackState.value.castName != null
        private var waitsOnSpeaker = false

        override fun hold() {
            waitsOnSpeaker = isOnSpeaker
            controller?.pause()
        }

        override fun goOn() {
            // Its speaker is gone, and the phone waits for Play.
            if (waitsOnSpeaker && !isOnSpeaker) return
            controller?.takeUnless(::isPlayingOrStarting)?.let(::prepareAndPlayFromCurrentState)
        }
    }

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
                        durationMs = item.mediaMetadata.durationMs ?: 0L,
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

    private fun effectivePositionMs(active: MediaController): Long =
        (active.currentPosition.coerceAtLeast(0L) + SoulbeetMediaRepository.shared.streamBaseOffsetMs.value)
            .coerceAtLeast(0L)

    private fun effectiveBufferedPositionMs(active: MediaController): Long =
        (active.bufferedPosition.coerceAtLeast(0L) + SoulbeetMediaRepository.shared.streamBaseOffsetMs.value)
            .coerceAtLeast(0L)

    private fun clearPendingSeek(updateRepo: Boolean = true) {
        val hadPending = pendingSeekTargetMs != null
        pendingSeekTimeoutJob?.cancel()
        pendingSeekTimeoutJob = null
        pendingSeekTargetMs = null
        pendingSeekTrackId = null
        pendingSeekDispatchedAtMs = 0L
        pendingSeekReadyAtMs = 0L
        deferredSeekOnSeekable = false
        if (updateRepo && hadPending) {
            val active = controller
            val state = SoulbeetMediaRepository.shared.playbackState.value
            SoulbeetMediaRepository.shared.updatePlaybackStatus(
                isPlaying = active?.isPlaying ?: state.isPlaying,
                isBuffering = active?.let { it.playbackState == Player.STATE_BUFFERING } ?: false,
                positionMs = _playbackPositionMs.value,
                durationMs = SoulbeetMediaRepository.shared.effectiveDurationMs(active?.duration),
                bufferedPositionMs = active?.let { effectiveBufferedPositionMs(it) } ?: state.bufferedPositionMs,
                isSeekPending = false,
                isCurrentItemSeekable = active?.isCurrentMediaItemSeekable ?: state.isCurrentItemSeekable,
                playWhenReady = active?.playWhenReady ?: state.playWhenReady,
            )
        }
    }

    /** Neither a restored queue nor a song whose source is lost has anything to seek in. */
    private fun waitsForStart(active: MediaController): Boolean = active.currentMediaItem != null &&
        (active.playbackState == Player.STATE_IDLE || SoulbeetMediaRepository.shared.sourceLost)

    /** The service starts the song at [positionMs] when it is prepared again. */
    private fun keepPlaceForStart(active: MediaController, positionMs: Long) {
        clearPendingSeek(updateRepo = false)
        active.seekTo(active.currentMediaItemIndex, positionMs)
        _playbackPositionMs.value = positionMs
        publishBufferedAndStatus(active, positionMs)
        _snapshotTriggerFlow.tryEmit(Unit)
    }

    private fun schedulePendingSeekTimeout() {
        pendingSeekTimeoutJob?.cancel()
        if (pendingSeekTargetMs == null) return
        val now = SystemClock.elapsedRealtime()
        val remainingAbsoluteMs =
            (PENDING_SEEK_MAX_BUFFERING_TIMEOUT_MS - (now - pendingSeekDispatchedAtMs))
                .coerceAtLeast(0L)
        val active = controller
        val isBuffering = active?.playbackState == Player.STATE_BUFFERING
        val delayMs = if (isBuffering) {
            remainingAbsoluteMs
        } else {
            val readyAnchor = pendingSeekReadyAtMs.takeIf { it > 0L } ?: pendingSeekDispatchedAtMs
            val remainingReadyMs = (PENDING_SEEK_TIMEOUT_MS - (now - readyAnchor))
                .coerceAtLeast(0L)
            minOf(remainingReadyMs, remainingAbsoluteMs)
        }
        pendingSeekTimeoutJob = scope.launch {
            delay(delayMs + 100L)
            if (pendingSeekTargetMs == null) return@launch
            val current = controller
            if (current != null) {
                val reportedPos = resolveReportedPositionMs(current)
                _playbackPositionMs.value = reportedPos
                publishBufferedAndStatus(current, reportedPos)
                if (pendingSeekTargetMs != null) {
                    schedulePendingSeekTimeout()
                }
            } else {
                clearPendingSeek(updateRepo = true)
            }
        }
    }

    private fun maybeFulfillDeferredSeek(active: MediaController) {
        if (!deferredSeekOnSeekable) return
        val target = pendingSeekTargetMs ?: run {
            deferredSeekOnSeekable = false
            return
        }
        val trackId = currentTrackIdOf(active)
        if (pendingSeekTrackId != null && trackId != null && trackId != pendingSeekTrackId) {
            clearPendingSeek(updateRepo = true)
            return
        }
        if (waitsForStart(active)) {
            keepPlaceForStart(active, target)
            return
        }
        if (requiresServiceSeek(active)) {
            deferredSeekOnSeekable = false
            pendingSeekDispatchedAtMs = SystemClock.elapsedRealtime()
            pendingSeekReadyAtMs = 0L
            schedulePendingSeekTimeout()
            sendStreamSeek(active, target)
            return
        }
        if (active.isCommandAvailable(Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM) &&
            active.isCurrentMediaItemSeekable
        ) {
            deferredSeekOnSeekable = false
            val effectivePos = effectivePositionMs(active)
            if (abs(effectivePos - target) > PENDING_SEEK_TOLERANCE_MS) {
                val now = SystemClock.elapsedRealtime()
                pendingSeekDispatchedAtMs = now
                pendingSeekReadyAtMs = if (active.playbackState == Player.STATE_READY) now else 0L
                schedulePendingSeekTimeout()
                val curIdx = active.currentMediaItemIndex
                if (curIdx != C.INDEX_UNSET) {
                    active.seekTo(curIdx, target)
                } else {
                    active.seekTo(target)
                }
            }
        }
    }

    private fun resolveReportedPositionMs(
        active: MediaController,
        rawPlayerPositionMs: Long? = null,
    ): Long {
        val baseOffset = SoulbeetMediaRepository.shared.streamBaseOffsetMs.value
        val effectivePos = ((rawPlayerPositionMs ?: active.currentPosition).coerceAtLeast(0L) + baseOffset)
            .coerceAtLeast(0L)
        val target = pendingSeekTargetMs ?: return effectivePos
        val trackId = currentTrackIdOf(active)
        if (pendingSeekTrackId != null && trackId != null && trackId != pendingSeekTrackId) {
            clearPendingSeek(updateRepo = true)
            return effectivePos
        }
        val now = SystemClock.elapsedRealtime()
        val totalElapsed = now - pendingSeekDispatchedAtMs
        val isBuffering = active.playbackState == Player.STATE_BUFFERING
        if (active.playbackState == Player.STATE_READY && pendingSeekReadyAtMs == 0L) {
            pendingSeekReadyAtMs = now
            schedulePendingSeekTimeout()
        }
        val readyElapsed = if (pendingSeekReadyAtMs > 0L) now - pendingSeekReadyAtMs else 0L
        val arrived = active.playbackState == Player.STATE_READY &&
            !deferredSeekOnSeekable &&
            abs(effectivePos - target) <= PENDING_SEEK_TOLERANCE_MS
        val timedOut = when {
            totalElapsed > PENDING_SEEK_MAX_BUFFERING_TIMEOUT_MS -> true
            isBuffering -> false
            active.playbackState == Player.STATE_READY -> readyElapsed > PENDING_SEEK_TIMEOUT_MS
            else -> totalElapsed > PENDING_SEEK_TIMEOUT_MS
        }
        if (arrived || timedOut) {
            pendingSeekTimeoutJob?.cancel()
            pendingSeekTimeoutJob = null
            pendingSeekTargetMs = null
            pendingSeekTrackId = null
            pendingSeekDispatchedAtMs = 0L
            pendingSeekReadyAtMs = 0L
            deferredSeekOnSeekable = false
            SoulbeetMediaRepository.shared.updatePlaybackStatus(
                isPlaying = active.isPlaying,
                isBuffering = isBuffering,
                positionMs = effectivePos,
                durationMs = SoulbeetMediaRepository.shared.effectiveDurationMs(active.duration),
                bufferedPositionMs = effectiveBufferedPositionMs(active),
                isSeekPending = false,
                isCurrentItemSeekable = active.isCurrentMediaItemSeekable,
                playWhenReady = active.playWhenReady,
            )
            return effectivePos
        }
        return target
    }

    private fun publishBufferedAndStatus(active: MediaController, reportedPosMs: Long) {
        SoulbeetMediaRepository.shared.updatePlaybackStatus(
            isPlaying = active.isPlaying,
            isBuffering = active.playbackState == Player.STATE_BUFFERING,
            positionMs = reportedPosMs,
            durationMs = SoulbeetMediaRepository.shared.effectiveDurationMs(active.duration),
            bufferedPositionMs = effectiveBufferedPositionMs(active),
            isSeekPending = pendingSeekTargetMs != null,
            isCurrentItemSeekable = active.isCurrentMediaItemSeekable,
            playWhenReady = active.playWhenReady,
        )
    }

    private val playerListener = object : Player.Listener {
        override fun onIsPlayingChanged(isPlaying: Boolean) {
            val active = controller ?: return
            val reportedPos = resolveReportedPositionMs(active)
            _playbackPositionMs.value = reportedPos
            publishBufferedAndStatus(active, reportedPos)
            if (isPlaying) {
                startPositionTicker()
            } else {
                stopPositionTicker()
            }
            _snapshotTriggerFlow.tryEmit(Unit)
        }

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            val active = controller ?: return
            val reportedPos = resolveReportedPositionMs(active)
            _playbackPositionMs.value = reportedPos
            publishBufferedAndStatus(active, reportedPos)
        }

        override fun onPlaybackStateChanged(playbackState: Int) {
            val active = controller ?: return
            if (pendingSeekTargetMs != null) {
                if (playbackState == Player.STATE_BUFFERING) {
                    pendingSeekReadyAtMs = 0L
                    schedulePendingSeekTimeout()
                } else if (playbackState == Player.STATE_READY && pendingSeekReadyAtMs == 0L) {
                    pendingSeekReadyAtMs = SystemClock.elapsedRealtime()
                    schedulePendingSeekTimeout()
                }
            }
            maybeFulfillDeferredSeek(active)
            val reportedPos = resolveReportedPositionMs(active)
            _playbackPositionMs.value = reportedPos
            publishBufferedAndStatus(active, reportedPos)
        }

        override fun onAvailableCommandsChanged(availableCommands: Player.Commands) {
            val active = controller ?: return
            maybeFulfillDeferredSeek(active)
        }

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val active = controller ?: return
            clearPendingSeek(updateRepo = true)
            _playbackPositionMs.value = effectivePositionMs(active)
            syncQueueFlows(active)
            _snapshotTriggerFlow.tryEmit(Unit)
        }

        override fun onTimelineChanged(timeline: Timeline, reason: Int) {
            val active = controller ?: return
            maybeFulfillDeferredSeek(active)
            syncQueueFlows(active)
            val reportedPos = resolveReportedPositionMs(active)
            _playbackPositionMs.value = reportedPos
            publishBufferedAndStatus(active, reportedPos)
            _snapshotTriggerFlow.tryEmit(Unit)
        }

        override fun onPositionDiscontinuity(
            oldPosition: Player.PositionInfo,
            newPosition: Player.PositionInfo,
            reason: Int,
        ) {
            val active = controller
            if (oldPosition.mediaItemIndex != newPosition.mediaItemIndex ||
                oldPosition.mediaItem?.mediaId != newPosition.mediaItem?.mediaId
            ) {
                clearPendingSeek(updateRepo = true)
            }
            if (active != null) {
                val reportedPos = resolveReportedPositionMs(active, newPosition.positionMs)
                _playbackPositionMs.value = reportedPos
                publishBufferedAndStatus(active, reportedPos)
            } else {
                _playbackPositionMs.value = newPosition.positionMs.coerceAtLeast(0L)
            }
            if (reason == Player.DISCONTINUITY_REASON_SEEK) onTouched?.invoke()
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
            clearPendingSeek(updateRepo = true)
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
            .setConnectionHints(Bundle().apply { putBoolean(AutoCustomActions.HINT_APP_SCREENS, true) })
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
                _playbackPositionMs.value = effectivePositionMs(bound)
                syncQueueFlows(bound)
                if (bound.currentMediaItem != null) {
                    publishBufferedAndStatus(bound, _playbackPositionMs.value)
                }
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

    suspend fun restorePhoneQueue(): Boolean {
        val active = controller ?: return false
        if (active.mediaItemCount > 0) return true
        val command = SessionCommand(SoulbeetMediaLibraryService.ACTION_RESTORE_PHONE_QUEUE, Bundle.EMPTY)
        return try {
            val result = active.sendCustomCommand(command, Bundle.EMPTY).await()
            controller === active && result.resultCode == SessionResult.RESULT_SUCCESS
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            android.util.Log.w("SoulbeetMedia", "Could not restore the phone queue", e)
            false
        }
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

    private fun chooseMusic(action: (MediaController) -> Unit) {
        onMusicChosen?.invoke()
        withControllerOrQueue(action)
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
        queueEndless: List<Boolean> = emptyList(),
        continuation: PlaybackContinuation? = null,
        isNewPicks: Boolean = false,
    ) {
        if (tracks.isEmpty()) return
        queueResetGeneration.incrementAndGet()
        val safeIdx = startIndex.coerceIn(0, tracks.lastIndex)
        val safePos = startPositionMs.coerceAtLeast(0L)
        val mediaItems = tracks.mapIndexed { slot, track ->
            val item = AutoBrowseTree.mapTrack(
                track = track,
                artAuthority = artAuthority,
                isOfflineCached = offlineIds.contains(track.id),
                mediaUri = SoulbeetDataSourceFactory.trackUri(track.id),
                sourceLabel = sourceLabel,
                isAlbumContext = isAlbumContext,
                isEndless = queueEndless.getOrNull(slot) == true,
                isNewPick = isNewPicks,
            )
            if (slot == safeIdx && continuation != null) continuation.attachTo(item) else item
        }
        chooseMusic { active ->
            clearPendingSeek(updateRepo = false)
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
        dispatchEnqueue(mediaItems, enqueueNext = true)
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
        dispatchEnqueue(mediaItems, enqueueNext = false)
    }

    private fun dispatchEnqueue(
        mediaItems: List<MediaItem>,
        enqueueNext: Boolean,
    ) {
        val dispatchGen = queueResetGeneration.get()
        chooseMusic {
            scope.launch {
                enqueueDispatchMutex.withLock {
                    if (released || queueResetGeneration.get() != dispatchGen) return@withLock
                    val active = controller ?: return@withLock
                    val ops = planEnqueueChunks(
                        items = mediaItems,
                        enqueueNext = enqueueNext,
                        isQueueEmpty = active.mediaItemCount == 0,
                    )
                    val completed = dispatchEnqueueChunks(
                        ops = ops,
                        isStillValid = {
                            !released && queueResetGeneration.get() == dispatchGen && controller === active
                        },
                    ) { op ->
                        val args = Bundle().apply {
                            putParcelableArrayList(
                                AutoCustomActions.EXTRA_MEDIA_ITEMS,
                                mediaItemsToBundles(op.chunk),
                            )
                        }
                        active.sendCustomCommand(op.command, args)
                    }
                    if (completed) {
                        _snapshotTriggerFlow.tryEmit(Unit)
                    }
                }
            }
        }
    }

    fun replaceUpcoming(
        tracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    ) {
        if (tracks.isEmpty()) return
        queueResetGeneration.incrementAndGet()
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
        chooseMusic { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_REPLACE_UPCOMING, args)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun playContainer(mediaId: String, title: String? = null) {
        queueResetGeneration.incrementAndGet()
        val item = MediaItem.Builder()
            .setMediaId(mediaId)
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle(title)
                    .setIsPlayable(true)
                    .build(),
            )
            .build()
        chooseMusic { active ->
            clearPendingSeek(updateRepo = false)
            active.setMediaItem(item)
            active.prepare()
            active.play()
            _playbackPositionMs.value = 0L
        }
    }

    fun play() {
        chooseMusic { active ->
            if (!active.isPlaying) {
                prepareAndPlayFromCurrentState(active) { _playbackPositionMs.value = 0L }
            }
        }
    }

    fun pause() {
        chooseMusic { active ->
            if (active.isPlaying || active.playWhenReady) {
                active.pause()
            }
        }
    }

    fun togglePlayPause() {
        chooseMusic { active ->
            if (isPlayingOrStarting(active)) {
                active.pause()
            } else {
                prepareAndPlayFromCurrentState(active) { _playbackPositionMs.value = 0L }
            }
        }
    }

    /** The pick that plays was tapped again: the queue from before comes back, or playback pauses. */
    fun leavePicks() {
        chooseMusic { active ->
            clearPendingSeek(updateRepo = true)
            active.sendCustomCommand(AutoCustomActions.COMMAND_LEAVE_PICKS, Bundle.EMPTY)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    /** On the main looper. A member must never start a new controller or cancel a local choice. */
    internal fun controlByMember(pb: MediaPlaybackUiState, action: FfiMemberAction, volume: (Float) -> Unit): Boolean {
        val active = controller ?: return false
        if (released || !active.isConnected || active.playbackState != Player.STATE_READY ||
            pb.castName == null && active.deviceInfo.playbackType != DeviceInfo.PLAYBACK_TYPE_LOCAL ||
            active.playbackSuppressionReason != Player.PLAYBACK_SUPPRESSION_REASON_NONE ||
            currentTrackIdOf(active) != pb.currentTrackId || active.currentMediaItemIndex != pb.currentIndex ||
            active.isPlaying != pb.isPlaying || active.playWhenReady != pb.isPlaying ||
            pendingSeekTargetMs != null
        ) return false
        if (action !is FfiMemberAction.Volume) onTouched?.invoke()
        when (action) {
            FfiMemberAction.Play -> active.play()
            FfiMemberAction.Pause -> active.pause()
            FfiMemberAction.Next -> skipNextHere(active)
            FfiMemberAction.Previous -> skipPreviousHere(active)
            is FfiMemberAction.Seek -> seekTo(action.positionMs.toLong())
            is FfiMemberAction.Volume -> volume(action.volume)
        }
        return true
    }

    fun skipNext() = chooseMusic(::skipNextHere)

    private fun skipNextHere(active: MediaController) {
        clearPendingSeek(updateRepo = true)
        // Also offered on the last New pick, which the queue from before follows.
        if (active.isCommandAvailable(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)) {
            active.seekToNextMediaItem()
        } else {
            active.pause()
        }
    }

    /** Takes every copy of a song out of the queue that will not come back. */
    fun removeTrackFromQueue(trackId: String) {
        if (trackId.isEmpty()) return
        withControllerOrQueue { active ->
            // A drop asks for this again once Undo is over, when the song has mostly gone.
            val stands = (0 until active.mediaItemCount).any {
                AutoBrowseTree.resolveTrackId(active.getMediaItemAt(it)) == trackId
            }
            if (stands) cutQueue(key = null, trackId, takesCurrent = { currentTrackIdOf(it) == trackId })
        }
    }

    /**
     * Removes every occurrence of [trackId] from the active Media3 queue without interrupting the
     * one that plays (used for cross-device drops). In a paused player the next song takes its place.
     */
    fun removeUpcomingTrackFromQueue(trackId: String) {
        if (trackId.isBlank()) return
        withControllerOrQueue { active ->
            // Only the cut of the service brings back the queue that waits behind New picks.
            if (AutoBrowseTree.waitsWith(active, trackId)) {
                return@withControllerOrQueue active.cut(key = null, trackId, takesCurrent = true)
            }
            if (AutoBrowseTree.removeUpcomingTrackFromQueue(active, trackId) > 0) {
                syncQueueFlows(active)
                _snapshotTriggerFlow.tryEmit(Unit)
            }
        }
    }

    private fun restartCurrentItemAtZero(active: MediaController) {
        seekToStart(active)
        _playbackPositionMs.value = 0L
        _snapshotTriggerFlow.tryEmit(Unit)
    }

    fun skipPrevious() = chooseMusic(::skipPreviousHere)

    private fun skipPreviousHere(active: MediaController) {
        clearPendingSeek(updateRepo = true)
        if (effectivePositionMs(active) > 3_000L) {
            restartCurrentItemAtZero(active)
        } else {
            val prevIdx = active.previousMediaItemIndex
            if (prevIdx != C.INDEX_UNSET) {
                active.seekTo(prevIdx, C.TIME_UNSET)
            } else {
                restartCurrentItemAtZero(active)
            }
        }
    }

    fun seekTo(positionMs: Long) {
        val clamped = positionMs.coerceAtLeast(0L)
        withControllerOrQueue { active ->
            onTouched?.invoke()
            if (waitsForStart(active)) {
                keepPlaceForStart(active, clamped)
                return@withControllerOrQueue
            }
            val currentTrackId = currentTrackIdOf(active)
            val now = SystemClock.elapsedRealtime()
            _playbackPositionMs.value = clamped
            pendingSeekTargetMs = clamped
            pendingSeekTrackId = currentTrackId
            pendingSeekDispatchedAtMs = now

            val state = SoulbeetMediaRepository.shared.playbackState.value
            SoulbeetMediaRepository.shared.updatePlaybackStatus(
                isPlaying = state.isPlaying,
                isBuffering = true,
                positionMs = clamped,
                durationMs = SoulbeetMediaRepository.shared.effectiveDurationMs(active.duration),
                bufferedPositionMs = effectiveBufferedPositionMs(active),
                isSeekPending = true,
                isCurrentItemSeekable = active.isCurrentMediaItemSeekable,
                playWhenReady = active.playWhenReady,
            )

            if (requiresServiceSeek(active)) {
                deferredSeekOnSeekable = false
                pendingSeekReadyAtMs = 0L
                schedulePendingSeekTimeout()
                sendStreamSeek(active, clamped)
            } else {
                deferredSeekOnSeekable =
                    !active.isCommandAvailable(Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM) ||
                        !active.isCurrentMediaItemSeekable
                pendingSeekReadyAtMs = if (active.playbackState == Player.STATE_READY) now else 0L
                schedulePendingSeekTimeout()
                val curIdx = active.currentMediaItemIndex
                if (curIdx != C.INDEX_UNSET) {
                    active.seekTo(curIdx, clamped)
                } else {
                    active.seekTo(clamped)
                }
            }
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun playQueueIndex(index: Int) {
        chooseMusic { active ->
            if (index in 0 until active.mediaItemCount) {
                clearPendingSeek(updateRepo = false)
                if (index == active.currentMediaItemIndex && requiresServiceSeek(active)) {
                    restartCurrentItemAtZero(active)
                    active.play()
                    return@chooseMusic
                }
                active.seekTo(index, 0L)
                prepareAndPlayFromCurrentState(active)
                _playbackPositionMs.value = 0L
                _snapshotTriggerFlow.tryEmit(Unit)
            }
        }
    }

    /** Minus one when the named song is gone. */
    private fun rowToRemove(active: Player, row: Int, songId: String?): Int {
        if (songId == null) return row
        val queue = List(active.mediaItemCount) { AutoBrowseTree.resolveTrackId(active.getMediaItemAt(it)) }
        return connectRowToRemove(queue, row.toUInt(), songId)?.toInt() ?: -1
    }

    private val takenByOthers = TakenByOthers()

    /**
     * Another device takes a row out and may ask for it back. It sees an older queue, so the song it
     * names is looked up in the queue of now.
     */
    fun removeQueueItemAt(row: Int, songId: String?) {
        withControllerOrQueue { active ->
            val index = rowToRemove(active, row, songId)
            if (index !in 0 until active.mediaItemCount) return@withControllerOrQueue
            val id = AutoBrowseTree.resolveTrackId(active.getMediaItemAt(index))
            cutEntry(takenByOthers.add(id, forget = ::forget), index, id) {}
        }
    }

    fun bringBack(songId: String, copies: Int): Boolean {
        val keys = takenByOthers.take(songId, copies).filter { it in openCuts.value }
        keys.forEach(::restore)
        return keys.isNotEmpty()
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
        chooseMusic { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_MOVE_QUEUE_ITEM, args)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    override val openCuts: StateFlow<Set<String>> = SoulbeetMediaRepository.shared.queueCuts

    override fun cutEntry(key: String, index: Int, trackId: String, onTaken: () -> Unit) =
        cutQueue(key, trackId, takesCurrent = { it.currentMediaItemIndex == index }, onTaken) {
            putInt(AutoCustomActions.EXTRA_INDEX, index)
        }

    override fun cutCopies(key: String, trackId: String) =
        cutQueue(key, trackId, takesCurrent = { currentTrackIdOf(it) == trackId })

    override fun cutUpNext(key: String, onTaken: () -> Unit) = cutQueue(key, trackId = "", { false }, onTaken) {
        putBoolean(AutoCustomActions.EXTRA_CUT_UP_NEXT, true)
    }

    override fun restore(key: String) = chooseMusic { it.sendCut(AutoCustomActions.COMMAND_RESTORE_QUEUE_CUT, key) }

    override fun forget(key: String) =
        withControllerOrQueue { it.sendCut(AutoCustomActions.COMMAND_FORGET_QUEUE_CUT, key) }

    private fun cutQueue(
        key: String?,
        trackId: String,
        takesCurrent: (MediaController) -> Boolean,
        onTaken: () -> Unit = {},
        extras: Bundle.() -> Unit = {},
    ) = chooseMusic { it.cut(key, trackId, takesCurrent(it), onTaken, extras) }

    /** Without a [key] there is no Undo. */
    private fun MediaController.cut(
        key: String?,
        trackId: String,
        takesCurrent: Boolean,
        onTaken: () -> Unit = {},
        extras: Bundle.() -> Unit = {},
    ) {
        if (takesCurrent) {
            clearPendingSeek(updateRepo = true)
            _playbackPositionMs.value = 0L
        }
        val args = Bundle().apply {
            putString(AutoCustomActions.EXTRA_CUT_KEY, key)
            putString(AutoBrowseTree.EXTRA_TRACK_ID, trackId)
            extras()
        }
        val answer = sendCustomCommand(AutoCustomActions.COMMAND_CUT_QUEUE, args)
        answer.addListener(
            {
                val taken = runCatching { answer.get().resultCode }.getOrNull() == SessionResult.RESULT_SUCCESS
                // Another queue may have taken over since.
                if (taken && key in openCuts.value) onTaken()
            },
            ContextCompat.getMainExecutor(context),
        )
        _snapshotTriggerFlow.tryEmit(Unit)
    }

    private fun MediaController.sendCut(command: SessionCommand, key: String) {
        sendCustomCommand(command, Bundle().apply { putString(AutoCustomActions.EXTRA_CUT_KEY, key) })
        _snapshotTriggerFlow.tryEmit(Unit)
    }

    fun setEndlessEnabled(enabled: Boolean) {
        val args = Bundle().apply {
            putBoolean(AutoCustomActions.EXTRA_PLAYBACK_ONLY, true)
            putBoolean(AutoCustomActions.EXTRA_ENABLED, enabled)
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_SET_ENDLESS, args)
            _snapshotTriggerFlow.tryEmit(Unit)
        }
    }

    fun setEndlessFeel(feel: String) {
        val args = Bundle().apply {
            putBoolean(AutoCustomActions.EXTRA_PLAYBACK_ONLY, true)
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
        chooseMusic { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_PROMOTE_ENDLESS_ITEM, args)
        }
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
        queueResetGeneration.incrementAndGet()
        if (Looper.myLooper() != Looper.getMainLooper()) {
            scope.launch { stopAndClear() }
            return
        }
        pendingActions.clear()
        clearPendingSeek(updateRepo = false)
        stopPositionTicker()
        controller?.let { active ->
            active.playWhenReady = false
            active.stop()
            active.clearMediaItems()
        }
        _playbackPositionMs.value = 0L
        _queueItems.value = emptyList()
        _queueTrackMetas.value = emptyList()
        _snapshotTriggerFlow.tryEmit(Unit)
    }

    private fun sendCustomAction(action: String, trackId: String): ListenableFuture<SessionResult>? {
        val active = controller ?: return null
        if (currentTrackIdOf(active) != trackId) return null
        val args = Bundle().apply { putString(AutoBrowseTree.EXTRA_TRACK_ID, trackId) }
        return active.sendCustomCommand(SessionCommand(action, Bundle.EMPTY), args)
    }

    fun setSleepTimerMinutes(minutes: Int) {
        val args = Bundle().apply {
            putInt(AutoCustomActions.EXTRA_SLEEP_MINUTES, minutes.coerceAtLeast(1))
            putBoolean(AutoCustomActions.EXTRA_SLEEP_END_OF_TRACK, false)
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_SET_SLEEP_TIMER, args)
        }
    }

    fun setSleepTimerEndOfTrack() {
        val args = Bundle().apply {
            putBoolean(AutoCustomActions.EXTRA_SLEEP_END_OF_TRACK, true)
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_SET_SLEEP_TIMER, args)
        }
    }

    fun extendSleepTimer(minutes: Int = 5) {
        val args = Bundle().apply {
            putInt(AutoCustomActions.EXTRA_SLEEP_MINUTES, minutes.coerceAtLeast(1))
        }
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_EXTEND_SLEEP_TIMER, args)
        }
    }

    fun cancelSleepTimer() {
        withControllerOrQueue { active ->
            active.sendCustomCommand(AutoCustomActions.COMMAND_CANCEL_SLEEP_TIMER, Bundle.EMPTY)
        }
    }

    /**
     * Dispatches a MediaSession custom action and suspends until [SessionResult] completes.
     * Returns `true` if the session handled the command with `RESULT_SUCCESS`, or `false` if no
     * controller is connected or the command returned an error.
     */
    suspend fun sendCustomActionAndAwait(action: String, trackId: String): Boolean {
        if (action == AutoCustomActions.ACTION_START_RADIO) onMusicChosen?.invoke()
        val future = sendCustomAction(action, trackId) ?: return false
        return runCatching {
            future.await().resultCode == SessionResult.RESULT_SUCCESS
        }.getOrDefault(false)
    }

    fun release() {
        released = true
        queueResetGeneration.incrementAndGet()
        pendingActions.clear()
        clearPendingSeek(updateRepo = false)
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
                val reportedPos = resolveReportedPositionMs(active)
                _playbackPositionMs.value = reportedPos
                publishBufferedAndStatus(active, reportedPos)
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
        private const val PENDING_SEEK_TOLERANCE_MS: Long = 2_000L
        private const val PENDING_SEEK_TIMEOUT_MS: Long = 8_000L
        private const val PENDING_SEEK_MAX_BUFFERING_TIMEOUT_MS: Long = 45_000L
        internal const val ENQUEUE_IPC_CHUNK_SIZE: Int = 50

        private fun currentTrackIdOf(active: MediaController): String? =
            active.currentMediaItem?.let { AutoBrowseTree.resolveTrackId(it) }?.takeIf { it.isNotBlank() }

        private fun requiresServiceSeek(active: MediaController): Boolean =
            active.currentMediaItem != null &&
                (SoulbeetMediaRepository.shared.streamBaseOffsetMs.value > 0L ||
                    SoulbeetMediaRepository.shared.sequentialTrackId?.let { it == currentTrackIdOf(active) } == true ||
                    (active.playbackState == Player.STATE_READY && !active.isCurrentMediaItemSeekable))

        private fun sendStreamSeek(active: MediaController, targetMs: Long) {
            val args = Bundle().apply {
                putString(AutoBrowseTree.EXTRA_TRACK_ID, currentTrackIdOf(active))
                putLong(SoulbeetMediaLibraryService.EXTRA_SEEK_TARGET_MS, targetMs)
            }
            active.sendCustomCommand(
                SessionCommand(SoulbeetMediaLibraryService.ACTION_SEEK_NON_SEEKABLE_STREAM, Bundle.EMPTY),
                args,
            )
        }

        private fun seekToStart(active: MediaController) {
            when {
                requiresServiceSeek(active) -> sendStreamSeek(active, 0L)
                active.currentMediaItemIndex == C.INDEX_UNSET -> active.seekToDefaultPosition()
                else -> active.seekTo(active.currentMediaItemIndex, 0L)
            }
        }

        /** Media3 can retain playWhenReady after the last song ends. */
        internal fun isPlayingOrStarting(active: Player): Boolean =
            active.isPlaying || active.playWhenReady &&
                (active.playbackState == Player.STATE_READY || active.playbackState == Player.STATE_BUFFERING)

        internal fun prepareAndPlayFromCurrentState(active: MediaController, onRestart: () -> Unit = {}) {
            if (active.mediaItemCount > 0) {
                when (active.playbackState) {
                    Player.STATE_IDLE -> active.prepare()
                    Player.STATE_ENDED -> {
                        seekToStart(active)
                        onRestart()
                    }
                }
            }
            active.play()
        }

        internal data class EnqueueDispatchOp<T>(
            val command: SessionCommand,
            val chunk: List<T>,
        )

        /**
         * Splits large track lists into Binder-safe custom-command chunks while preserving exact
         * playback order:
         * - `enqueueNext` on a non-empty queue dispatches chunks in reverse order with
         *   [AutoCustomActions.COMMAND_ENQUEUE_NEXT] so chunks land `[0..49, 50..99, ...]`
         *   immediately after the current track.
         * - `enqueueNext` on an empty queue seeds `[0..49]` with
         *   [AutoCustomActions.COMMAND_ENQUEUE_NEXT] (setting `playWhenReady = false`) and appends
         *   remaining chunks in forward order with [AutoCustomActions.COMMAND_ENQUEUE_LAST] so
         *   track 0 stays at index 0.
         * - `enqueueLast` dispatches chunks in forward order with
         *   [AutoCustomActions.COMMAND_ENQUEUE_LAST].
         */
        internal suspend fun <T> dispatchEnqueueChunks(
            ops: List<EnqueueDispatchOp<T>>,
            isStillValid: () -> Boolean = { true },
            sendChunk: (EnqueueDispatchOp<T>) -> ListenableFuture<SessionResult>,
        ): Boolean {
            for (op in ops) {
                if (!isStillValid()) return false
                val result = runCatching { sendChunk(op).await() }.getOrNull() ?: return false
                if (result.resultCode != SessionResult.RESULT_SUCCESS) return false
            }
            return true
        }

        internal fun <T> planEnqueueChunks(
            items: List<T>,
            enqueueNext: Boolean,
            isQueueEmpty: Boolean,
            chunkSize: Int = ENQUEUE_IPC_CHUNK_SIZE,
        ): List<EnqueueDispatchOp<T>> {
            if (items.isEmpty()) return emptyList()
            val safeChunkSize = chunkSize.coerceAtLeast(1)
            val chunks = items.chunked(safeChunkSize)
            if (chunks.size == 1) {
                val cmd = if (enqueueNext) {
                    AutoCustomActions.COMMAND_ENQUEUE_NEXT
                } else {
                    AutoCustomActions.COMMAND_ENQUEUE_LAST
                }
                return listOf(EnqueueDispatchOp(cmd, chunks[0]))
            }
            return if (enqueueNext) {
                if (isQueueEmpty) {
                    chunks.mapIndexed { index, chunk ->
                        val cmd = if (index == 0) {
                            AutoCustomActions.COMMAND_ENQUEUE_NEXT
                        } else {
                            AutoCustomActions.COMMAND_ENQUEUE_LAST
                        }
                        EnqueueDispatchOp(cmd, chunk)
                    }
                } else {
                    chunks.asReversed().map { chunk ->
                        EnqueueDispatchOp(AutoCustomActions.COMMAND_ENQUEUE_NEXT, chunk)
                    }
                }
            } else {
                chunks.map { chunk ->
                    EnqueueDispatchOp(AutoCustomActions.COMMAND_ENQUEUE_LAST, chunk)
                }
            }
        }
    }
}
