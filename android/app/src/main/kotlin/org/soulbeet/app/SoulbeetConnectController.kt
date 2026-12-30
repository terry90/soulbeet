package org.soulbeet.app

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import android.os.SystemClock
import androidx.core.content.ContextCompat
import androidx.media3.common.Player
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.data.ShareNotificationStateStore
import org.soulbeet.app.data.parseNotificationEpochSec
import org.soulbeet.app.data.toCachedSharePayload
import org.soulbeet.app.tv.TvConnect
import org.soulbeet.app.tv.TvConnectAction
import org.soulbeet.app.tv.tvPlaybackActive
import org.soulbeet.core.CoreEventListener
import org.soulbeet.core.FfiAcquireAndPlayEvent
import org.soulbeet.core.FfiAutoDownloadEvent
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDomainRevisions
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiMoveArrivals
import org.soulbeet.core.FfiLibraryImports
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberCommand
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.core.LibraryImportsListener
import org.soulbeet.core.TransferEventListener
import org.soulbeet.core.arrivingMusicStartsAtMs
import org.soulbeet.core.memberCommandMatches
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.ClipOverMusic
import org.soulbeet.media.PlaybackContinuation
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.QueueTrackMeta
import org.soulbeet.media.SoulbeetMediaRepository
import java.lang.ref.WeakReference
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs
import kotlin.math.roundToInt

data class RevisionsSyncSnapshot(
    val serverEpoch: String,
    val revisions: FfiDomainRevisions,
    val receivedAtMs: Long = System.currentTimeMillis(),
)

/**
 * UI-facing notifications emitted by [SoulbeetConnectController] for any active ViewModel to
 * observe without coupling Connect background handling to an Activity or ViewModel lifecycle.
 */
sealed class ConnectControllerEvent {
    data class SyncCompleted(val report: FfiSyncReport) : ConnectControllerEvent()
    data class OutboxDrained(val report: FfiDrainReport) : ConnectControllerEvent()
    data class TransferImported(val title: String) : ConnectControllerEvent()
    data class RevisionsSync(
        val serverEpoch: String,
        val revisions: FfiDomainRevisions,
    ) : ConnectControllerEvent()
    data class DomainChanged(
        val domain: String,
        val rev: ULong,
        val curationPatch: FfiCurationPatch?,
        val resourceId: String?,
    ) : ConnectControllerEvent()
    data class AcquireAndPlay(val event: FfiAcquireAndPlayEvent) : ConnectControllerEvent()
    data class AutoDownload(val event: FfiAutoDownloadEvent) : ConnectControllerEvent()
    data class NotificationReceived(
        val notification: FfiUserNotification,
        val rev: ULong,
    ) : ConnectControllerEvent()
    data class TransferEventsLagged(val skipped: ULong) : ConnectControllerEvent()
    data class Notice(val message: String, val isError: Boolean = false) : ConnectControllerEvent()
    data class PlaybackHandedOffLocally(
        val queueIds: List<String> = emptyList(),
        val sourceLabel: String? = null,
    ) : ConnectControllerEvent()
}

internal interface ConnectPlaybackBridge {
    val isConnected: StateFlow<Boolean>
    val playbackPositionMs: StateFlow<Long>
    val shuffleEnabled: StateFlow<Boolean>
    val repeatMode: StateFlow<Int>
    val queueItems: StateFlow<List<FfiConnectQueueItem>>
    val snapshotTriggerFlow: SharedFlow<Unit>

    fun controlByMember(pb: MediaPlaybackUiState, action: FfiMemberAction, volume: (Float) -> Unit): Boolean
    fun play()
    fun pause()
    fun togglePlayPause()
    fun skipNext()
    fun skipPrevious()
    fun seekTo(positionMs: Long)
    fun setShuffleEnabled(enabled: Boolean)
    fun setRepeatMode(repeatMode: Int)
    fun setEndlessEnabled(enabled: Boolean)
    fun playQueueIndex(index: Int)
    fun removeQueueItemAt(index: Int, songId: String?)

    /** Puts the last [copies] of a removed song back where they were. False when their places are gone. */
    fun bringBack(songId: String, copies: Int): Boolean
    fun removeUpcomingTrackFromQueue(trackId: String)
    fun enqueueNext(
        tracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    )
    fun enqueueLast(
        tracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    )
    fun replaceUpcoming(
        tracks: List<FfiTrack>,
        offlineIds: Set<String> = emptySet(),
        sourceLabel: String? = null,
    )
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
    )
}

private class MediaControllerConnectBridge(
    private val delegate: MediaControllerBridge,
) : ConnectPlaybackBridge {
    override val isConnected: StateFlow<Boolean> get() = delegate.isConnected
    override val playbackPositionMs: StateFlow<Long> get() = delegate.playbackPositionMs
    override val shuffleEnabled: StateFlow<Boolean> get() = delegate.shuffleEnabled
    override val repeatMode: StateFlow<Int> get() = delegate.repeatMode
    override val queueItems: StateFlow<List<FfiConnectQueueItem>> get() = delegate.queueItems
    override val snapshotTriggerFlow: SharedFlow<Unit> get() = delegate.snapshotTriggerFlow

    override fun controlByMember(pb: MediaPlaybackUiState, action: FfiMemberAction, volume: (Float) -> Unit) =
        delegate.controlByMember(pb, action, volume)
    override fun play() = delegate.play()
    override fun pause() = delegate.pause()
    override fun togglePlayPause() = delegate.togglePlayPause()
    override fun skipNext() = delegate.skipNext()
    override fun skipPrevious() = delegate.skipPrevious()
    override fun seekTo(positionMs: Long) = delegate.seekTo(positionMs)
    override fun setShuffleEnabled(enabled: Boolean) = delegate.setShuffleEnabled(enabled)
    override fun setRepeatMode(repeatMode: Int) = delegate.setRepeatMode(repeatMode)
    override fun setEndlessEnabled(enabled: Boolean) = delegate.setEndlessEnabled(enabled)
    override fun playQueueIndex(index: Int) = delegate.playQueueIndex(index)
    override fun removeQueueItemAt(index: Int, songId: String?) = delegate.removeQueueItemAt(index, songId)
    override fun bringBack(songId: String, copies: Int) = delegate.bringBack(songId, copies)
    override fun removeUpcomingTrackFromQueue(trackId: String) = delegate.removeUpcomingTrackFromQueue(trackId)
    override fun enqueueNext(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) =
        delegate.enqueueNext(tracks = tracks, offlineIds = offlineIds, sourceLabel = sourceLabel)
    override fun enqueueLast(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) =
        delegate.enqueueLast(tracks = tracks, offlineIds = offlineIds, sourceLabel = sourceLabel)
    override fun replaceUpcoming(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) =
        delegate.replaceUpcoming(tracks = tracks, offlineIds = offlineIds, sourceLabel = sourceLabel)
    override fun playQueueAtPosition(
        tracks: List<FfiTrack>,
        startIndex: Int,
        startPositionMs: Long,
        autoPlay: Boolean,
        offlineIds: Set<String>,
        sourceLabel: String?,
        shuffle: Boolean?,
        repeatMode: Int?,
        isAlbumContext: Boolean,
        queueEndless: List<Boolean>,
        continuation: PlaybackContinuation?,
    ) = delegate.playQueueAtPosition(
        tracks = tracks,
        startIndex = startIndex,
        startPositionMs = startPositionMs,
        autoPlay = autoPlay,
        offlineIds = offlineIds,
        sourceLabel = sourceLabel,
        shuffle = shuffle,
        repeatMode = repeatMode,
        isAlbumContext = isAlbumContext,
        queueEndless = queueEndless,
        continuation = continuation,
    )
}

/**
 * Application-scoped Soulbeet Connect 2.0 & Transfers controller.
 *
 * Lives on [SoulbeetApplication] so incoming [FfiConnectCommand]s (Play, Pause, Seek, Volume,
 * Shuffle, Repeat, Queue edits, LoadQueue, TransferPlayback) and periodic 5-second local playback
 * snapshots keep running reliably even when `MainActivity` is destroyed or backgrounded while
 * `SoulbeetMediaLibraryService` is playing.
 *
 * Holds only `applicationContext` (never an Activity context) and never retains a strong reference
 * to `SoulbeetCoreHandle` inside UniFFI callback listeners.
 */
class SoulbeetConnectController internal constructor(
    private val appContext: Context?,
    private val appScope: CoroutineScope,
    private val playbackBridge: ConnectPlaybackBridge,
    private val mediaRepository: SoulbeetMediaRepository = SoulbeetMediaRepository.shared,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val mainDispatcher: CoroutineDispatcher = Dispatchers.Main,
    private val coreAwaitProvider: suspend () -> CoreClient? = { SoulbeetCoreProvider.awaitOrNull() },
    private val coreGetProvider: () -> CoreClient? = { SoulbeetCoreProvider.getOrNull() },
    private val shareNotificationStateStore: ShareNotificationStateStore? = null,
    private val isAppInForegroundProvider: () -> Boolean = { SoulbeetApplication.isAppInForeground.value },
    private val postSingleShareAction: (
        context: Context,
        notificationId: String,
        batchId: String,
        title: String,
        body: String,
        silent: Boolean,
    ) -> Boolean = { ctx, id, batchId, title, body, silent ->
        ShareNotificationManager.postSingleShare(ctx, id, batchId, title, body, silent)
    },
    private val reconcileNotificationsAction: (Context, Set<String>) -> Unit = { ctx, unreadIds ->
        ShareNotificationManager.reconcileActiveNotifications(ctx, unreadIds)
    },
    private val configProvider: (suspend () -> PersistedAppConfig?)? = null,
    private val words: (Int) -> String = { id -> appContext?.let { LocalizedContext.wrapSaved(it).getString(id) }.orEmpty() },
) {
    constructor(
        appContext: Context,
        appScope: CoroutineScope,
        mediaBridge: MediaControllerBridge,
        mediaRepository: SoulbeetMediaRepository = SoulbeetMediaRepository.shared,
        shareNotificationStateStore: ShareNotificationStateStore? =
            (appContext.applicationContext as? SoulbeetApplication)?.shareNotificationStateStore
                ?: ShareNotificationStateStore(appContext),
    ) : this(
        appContext = appContext,
        appScope = appScope,
        playbackBridge = MediaControllerConnectBridge(mediaBridge),
        mediaRepository = mediaRepository,
        shareNotificationStateStore = shareNotificationStateStore,
        configProvider = {
            (appContext.applicationContext as? SoulbeetApplication)?.preferencesStore?.getSnapshot()
        },
    )

    private data class QueuedConnectCommand(
        val command: FfiConnectCommand,
        val generation: Long,
        val sender: String,
        val tvWasIdle: Boolean,
        val tvClaim: CompletableDeferred<Unit>?,
    )

    private val audioManager: AudioManager? =
        appContext?.getSystemService(Context.AUDIO_SERVICE) as? AudioManager

    internal val known = KnownDevices()

    @Volatile
    private var ownDeviceId = ""

    @Volatile
    private var isLeaving = false

    /** The device this phone controls, also for a process without a screen. */
    /** Left on a screen or without one. */
    internal val leftDevices = LeftDevices()

    internal val controlled = ControlledDevice(
        context = appContext,
        repository = mediaRepository,
        core = coreAwaitProvider,
        room = ::room,
        connectState = { _connectState.value },
        left = leftDevices,
        ownDeviceId = { ownDeviceId },
        names = { state -> DeviceNames(known.meet(state, ownDeviceId)) },
        scope = appScope,
    )

    private val takenMusic = TakenMusic()

    internal val tvConnect = appContext?.takeIf { it.isTelevision }?.let(::TvConnect)

    /** The move of the music that was asked for on this device. */
    val moves = DeviceMoves(appScope)
    private val savedMove = SavedMove(appContext)

    // The core is loaded when music arrives, not when the app starts.
    private val arrivals by lazy { FfiMoveArrivals() }

    private val _connectState = MutableStateFlow<FfiConnectState?>(null)
    @Volatile
    private var connectRevision = 0L
    val connectState: StateFlow<FfiConnectState?> = _connectState.asStateFlow()

    private val _isConnectingConnectWs = MutableStateFlow(false)
    val isConnectingConnectWs: StateFlow<Boolean> = _isConnectingConnectWs.asStateFlow()

    private val _transferSnapshot = MutableStateFlow<FfiTransferSnapshot?>(null)
    val transferSnapshot: StateFlow<FfiTransferSnapshot?> = _transferSnapshot.asStateFlow()

    private val _libraryImports = MutableStateFlow<FfiLibraryImports?>(null)
    val libraryImports: StateFlow<FfiLibraryImports?> = _libraryImports.asStateFlow()

    private val _cacheStats = MutableStateFlow<FfiCacheStats?>(null)
    val cacheStats: StateFlow<FfiCacheStats?> = _cacheStats.asStateFlow()

    private val _lastRevisionsSync = MutableStateFlow<RevisionsSyncSnapshot?>(null)
    val lastRevisionsSync: StateFlow<RevisionsSyncSnapshot?> = _lastRevisionsSync.asStateFlow()

    private val _pendingDomainRefreshEpoch = MutableStateFlow(0L)
    val pendingDomainRefreshEpoch: StateFlow<Long> = _pendingDomainRefreshEpoch.asStateFlow()

    private val _pendingNotificationsRefreshEpoch = MutableStateFlow(0L)
    val pendingNotificationsRefreshEpoch: StateFlow<Long> = _pendingNotificationsRefreshEpoch.asStateFlow()

    fun notifyNotificationsChanged() {
        _pendingNotificationsRefreshEpoch.update { it + 1L }
    }

    private val _events = MutableSharedFlow<ConnectControllerEvent>(extraBufferCapacity = 128)
    val events: SharedFlow<ConnectControllerEvent> = _events.asSharedFlow()

    private val attached = AtomicBoolean(false)
    private val attachedCoreLock = Any()
    private var attachedCoreRef: WeakReference<CoreClient>? = null

    private val commandGeneration = AtomicLong(0L)
    private val commandChannel = Channel<QueuedConnectCommand>(Channel.UNLIMITED)
    private val commandWorkerLock = Any()
    private var activeQueueCommand: Job? = null

    private val connectWsJob = AtomicReference<Job?>(null)
    private val connectWsGen = AtomicLong(0L)
    private val connectTransfersWsJob = AtomicReference<Job?>(null)

    private val periodicSnapshotJob = AtomicReference<Job?>(null)
    private val volumeDebounceJob = AtomicReference<Job?>(null)
    private val snapshotPublishJob = AtomicReference<Job?>(null)
    private val commandWorkerJob = AtomicReference<Job?>(null)

    @Volatile
    private var lastNonZeroVolumeIndex: Int = -1

    @Volatile
    private var lastPublishedVolume: Float = -1f

    @Volatile
    private var lastPublishedMuted: Boolean? = null

    private val volumeReceiverLock = Any()
    private var volumeReceiverRegistered: Boolean = false

    private val networkWatch = appContext?.let { NetworkWatch(it, ::askAgainOverNewNetwork) }

    private val volumeReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (!attached.get()) return
            val action = intent?.action ?: return
            if (action == ACTION_VOLUME_CHANGED) {
                val streamType = intent.getIntExtra(EXTRA_VOLUME_STREAM_TYPE, -1)
                if (streamType != AudioManager.STREAM_MUSIC) return
            } else if (action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                // If the owner already paused, Media3 won't send another playWhenReady change.
                if (mediaRepository.playbackState.value.currentTrackId != null) {
                    mediaRepository.observePlayWhenReady(false, Player.PLAY_WHEN_READY_CHANGE_REASON_AUDIO_BECOMING_NOISY)
                }
                return
            }
            val (vol, muted) = readSystemVolume()
            if (vol == lastPublishedVolume && muted == lastPublishedMuted) return
            val job = appScope.launch(start = CoroutineStart.LAZY) {
                delay(VOLUME_DEBOUNCE_MS)
                if (!attached.get()) return@launch
                val pb = mediaRepository.playbackState.value
                if (pb.currentTrackId != null || pb.isPlaying) {
                    pushPlaybackSnapshotNow()
                }
            }
            if (replaceJobGuarded(volumeDebounceJob, job, requireAttached = true)) {
                job.start()
            }
        }
    }

    init {
        registerVolumeObserver()
        observeLocalPlaybackForConnect()
        observeControlledDevice()
        observeOpenMove()
        if (tvConnect != null) observeTvPresence()
    }

    private fun observeOpenMove() {
        savedMove.read()?.let(moves::goOn)
        appScope.launch { moves.open.collect(savedMove::write) }
        appScope.launch { moves.arrived.collect { followWithoutScreen() } }
        appScope.launch { SoulbeetApplication.isAppInForeground.collect { if (it) moves.looksAtTheClock() } }
    }

    /** Widget and notification go on with the device that has the music, also after the app was closed. */
    fun goOnWithoutScreen() {
        controlled.goOnWithoutScreen(_connectState.value)
        followWithoutScreen()
        // A new process has no connection yet and would never learn what plays there.
        if (controlled.followed != null) appScope.launch { room { true } }
    }

    private fun followWithoutScreen() {
        val move = moves.arrived.value ?: return
        if (controlled.follow(move, _connectState.value)) moves.forget()
    }

    private fun observeControlledDevice() {
        appScope.launch { _connectState.collect(controlled::heard) }
        appScope.launch {
            val context = appContext ?: return@launch
            combine(ControlledPlayer.current, mediaRepository.localeVersion) { there, _ -> there }.collect { there ->
                mediaRepository.elsewhere.value = there?.inNotification(LocalizedContext.wrapSaved(context).resources) { act ->
                    appScope.launch(mainDispatcher) { act() }
                }
            }
        }
        appScope.launch {
            mediaRepository.playbackState.map { it.isPlaying || it.playWhenReady }.distinctUntilChanged()
                .collect { plays -> if (plays) controlled.playsHere() }
        }
        appScope.launch { mediaRepository.playbackState.collect(takenMusic::follow) }
    }

    private fun tvIdle() = tvConnect != null && !isAppInForegroundProvider() &&
        !mediaRepository.playbackState.value.tvPlaybackActive

    private fun observeTvPresence() {
        appScope.launch(ioDispatcher) {
            combine(SoulbeetApplication.isAppInForeground, mediaRepository.playbackState) { visible, playback ->
                visible || playback.tvPlaybackActive
            }.distinctUntilChanged().collect { available ->
                if (available || !tvIdle() || !attached.get()) return@collect
                // A queue still loading when the listener leaves must not start audio later.
                supersedeQueueCommand()
                tvConnect?.cancelClaim()
                val core = coreGetProvider() ?: return@collect
                val gen = connectWsGen.incrementAndGet()
                cancelJob(connectWsJob)
                _isConnectingConnectWs.value = false
                _connectState.value = null
                runCatching { core.disconnectWs() }

                // Reopening during disconnect can race the foreground connection check.
                if (tvIdle()) return@collect
                val cfg = runCatching { configProvider?.invoke() }.getOrNull() ?: return@collect
                if (attached.get() && gen == connectWsGen.get() && core === coreGetProvider()) {
                    launchConnectWsDial(core, cfg)
                }
            }
        }
    }

    private fun replaceJob(ref: AtomicReference<Job?>, newJob: Job?) {
        ref.getAndSet(newJob)?.cancel()
    }

    private fun replaceJobGuarded(
        ref: AtomicReference<Job?>,
        newJob: Job,
        requireAttached: Boolean = true,
    ): Boolean {
        replaceJob(ref, newJob)
        if (requireAttached && !attached.get()) {
            ref.compareAndSet(newJob, null)
            newJob.cancel()
            return false
        }
        return true
    }

    private fun cancelJob(ref: AtomicReference<Job?>) {
        ref.getAndSet(null)?.cancel()
    }

    // Preserve FIFO for additive edits. A pause or replacement can cancel even the current
    // network batch without stopping this worker or allowing a stale edit to reach the player.
    private suspend fun runQueueCommand(queued: QueuedConnectCommand) = coroutineScope {
        val task = synchronized(commandWorkerLock) {
            if (queued.generation != commandGeneration.get()) return@coroutineScope
            launch(start = CoroutineStart.LAZY) {
                handleConnectCommand(queued)
            }.also { activeQueueCommand = it }
        }
        // The claim can expire while this command waits its turn or while it fetches songs.
        queued.tvClaim?.invokeOnCompletion { failure -> if (failure != null) task.cancel() }
        try {
            task.join()
        } finally {
            synchronized(commandWorkerLock) {
                if (activeQueueCommand === task) activeQueueCommand = null
            }
        }
    }

    private fun ensureCommandWorkerRunning() {
        synchronized(commandWorkerLock) {
            if (commandWorkerJob.get()?.isActive == true) return
            val job = appScope.launch(start = CoroutineStart.LAZY) {
                for (queued in commandChannel) {
                    if (isLeaving) continue
                    when (queued.command) {
                        is FfiConnectCommand.EnqueueNext,
                        is FfiConnectCommand.EnqueueLast,
                        is FfiConnectCommand.ReplaceUpcoming,
                        is FfiConnectCommand.LoadQueue,
                        is FfiConnectCommand.TransferPlayback,
                        -> runQueueCommand(queued)
                        else -> handleConnectCommand(queued)
                    }
                }
            }
            if (replaceJobGuarded(commandWorkerJob, job, requireAttached = false)) {
                job.start()
            }
        }
    }

    /** Music that is still looked up for an earlier command does not start any more. */
    internal fun supersedeQueueCommand(): Long = synchronized(commandWorkerLock) {
        val next = commandGeneration.incrementAndGet()
        activeQueueCommand?.cancel()
        next
    }

    internal fun enqueueConnectCommand(command: FfiConnectCommand, sender: String = "") {
        if (isLeaving) return
        val tvClaim = tvConnect?.claimFor(command)
        if (command is FfiConnectCommand.TransferPlayback) {
            val askedHere = moves.open.value?.let { it.to == null } == true || tvClaim != null
            if (!arrivals.take(command.moveId, command.snapshot, moves.clock().toULong())) return
            if (askedHere) arrivals.askedHere()
            moves.forgetMove()
        }
        val gen = when (command) {
            is FfiConnectCommand.Pause,
            is FfiConnectCommand.LoadQueue,
            is FfiConnectCommand.TransferPlayback,
            is FfiConnectCommand.ReplaceUpcoming,
            -> supersedeQueueCommand()
            else -> commandGeneration.get()
        }
        ensureCommandWorkerRunning()
        val tvWasIdle = tvConnect != null && !mediaRepository.playbackState.value.tvPlaybackActive
        commandChannel.trySend(QueuedConnectCommand(command, gen, sender, tvWasIdle, tvClaim))
    }

    /** The connection to the other devices is lost. A song that was sent here and has not started yet waits. */
    private fun losesTheOthers() {
        appScope.launch(mainDispatcher) {
            val now = mediaRepository.playbackState.value
            if (arrivals.lost(now.currentTrackId, now.isPlaying, !now.isPlaying && now.playWhenReady)) playbackBridge.pause()
        }
    }

    /** The first list after a break says whether somebody still waits for that song. */
    private fun findsTheOthers(state: FfiConnectState) {
        appScope.launch(mainDispatcher) {
            if (!arrivals.holds()) return@launch
            val here = ownDeviceId.ifBlank { configProvider?.invoke()?.deviceId ?: return@launch }
            if (!attached.get() || _connectState.value != state) return@launch
            val now = mediaRepository.playbackState.value
            val wanted = arrivals.back(now.currentTrackId, here, state.devices, moves.clock().toULong())
            if (wanted && !now.playWhenReady) playbackBridge.play()
        }
    }

    private fun registerVolumeObserver() {
        val ctx = appContext ?: return
        synchronized(volumeReceiverLock) {
            if (volumeReceiverRegistered) return
            val filter = IntentFilter().apply {
                addAction(ACTION_VOLUME_CHANGED)
                addAction(ACTION_STREAM_MUTE_CHANGED)
                addAction(AudioManager.ACTION_AUDIO_BECOMING_NOISY)
            }
            val registered = runCatching {
                ContextCompat.registerReceiver(
                    ctx,
                    volumeReceiver,
                    filter,
                    ContextCompat.RECEIVER_NOT_EXPORTED,
                )
            }.isSuccess
            if (registered) {
                volumeReceiverRegistered = true
            }
        }
    }

    private fun unregisterVolumeObserver() {
        val ctx = appContext ?: return
        synchronized(volumeReceiverLock) {
            if (!volumeReceiverRegistered) return
            volumeReceiverRegistered = false
            runCatching {
                ctx.unregisterReceiver(volumeReceiver)
            }
        }
    }

    // Android Auto can be the only client of the service, without a view model.
    private fun refreshHeadlessHistory() {
        if (appContext == null || _events.subscriptionCount.value > 0) return
        appScope.launch(ioDispatcher) {
            val core = coreGetProvider() ?: return@launch
            if (!core.isOfflineOnly()) runCatching { core.refreshDiscoveryHistory() }
        }
    }

    /** Without a screen nobody else tells the player here what was decided about its songs. */
    private fun applyHeadlessCuration(patch: FfiCurationPatch) {
        val songId = patch.songId.trim()
        if (songId.isEmpty() || _events.subscriptionCount.value > 0) return
        appScope.launch(mainDispatcher) {
            controlled.heard(patch)
            mediaRepository.applyCuration(patch)
            if (patch.dropped == true && songId in mediaRepository.playbackState.value.queueTrackIds) {
                playbackBridge.removeUpcomingTrackFromQueue(songId)
            }
        }
    }

    private fun observeLocalPlaybackForConnect() {
        // Observe MediaPlaybackUiState changes (track, play/pause, queue, index) and run periodic 5s ticker while playing.
        appScope.launch {
            var prevTrackId: String? = null
            var prevPlaying = false
            var prevQueueIds: List<String> = emptyList()
            var prevQueueMetas: List<QueueTrackMeta> = emptyList()
            var prevIndex = -1
            var prevEndless = mediaRepository.playbackState.value.endlessEnabled
            var prevCuration: Any? = null
            var offeredToMembers = false

            combine(
                mediaRepository.playbackState, mediaRepository.inCar, mediaRepository.clip, playbackBridge.isConnected, moves.open,
            ) { pb, _, _, _, _ ->
                pb
            }.collectLatest { pb ->
                val trackChanged = pb.currentTrackId != prevTrackId
                val playChanged = pb.isPlaying != prevPlaying
                val queueChanged = pb.queueTrackIds != prevQueueIds ||
                    pb.queueTrackMetas != prevQueueMetas || pb.currentIndex != prevIndex
                val endlessChanged = pb.endlessEnabled != prevEndless
                val curation = Triple(pb.isPendingDiscovery, pb.isStarred, pb.userRating)
                val curationChanged = curation != prevCuration
                val offer = offersMemberControl(pb)
                val offerChanged = offeredToMembers != offer
                offeredToMembers = offer

                prevTrackId = pb.currentTrackId
                prevPlaying = pb.isPlaying
                prevQueueIds = pb.queueTrackIds
                prevQueueMetas = pb.queueTrackMetas
                prevIndex = pb.currentIndex
                prevEndless = pb.endlessEnabled
                prevCuration = curation

                if (pb.isPlaying) {
                    startPeriodicSnapshotPublisher()
                    ensureWsConnectedForActivePlayback()
                } else {
                    stopPeriodicSnapshotPublisher()
                }

                if (trackChanged || playChanged || queueChanged || endlessChanged || curationChanged || offerChanged) {
                    scheduleSnapshotPublish()
                }
            }
        }

        // Whoever starts the music here has decided about an open move, also without the app.
        appScope.launch {
            mediaRepository.playbackState.map { it.playWhenReady }.distinctUntilChanged()
                .collect { plays -> if (plays) moves.forgetMove() }
        }

        // Observe MediaControllerBridge triggers (seek, shuffle, repeat, queue edits, timeline updates).
        appScope.launch {
            playbackBridge.snapshotTriggerFlow.collect {
                scheduleSnapshotPublish()
            }
        }
    }

    private fun startPeriodicSnapshotPublisher() {
        if (!attached.get()) return
        val existing = periodicSnapshotJob.get()
        if (existing?.isActive == true) return
        val job = appScope.launch(start = CoroutineStart.LAZY) {
            while (isActive && attached.get()) {
                delay(PERIODIC_SNAPSHOT_INTERVAL_MS)
                val pb = mediaRepository.playbackState.value
                if (!pb.isPlaying || !attached.get()) break
                pushPlaybackSnapshotNow()
            }
        }
        if (periodicSnapshotJob.compareAndSet(existing, job)) {
            if (!attached.get()) {
                periodicSnapshotJob.compareAndSet(job, null)
                job.cancel()
            } else {
                job.start()
            }
        } else {
            job.cancel()
        }
    }

    private fun stopPeriodicSnapshotPublisher() {
        cancelJob(periodicSnapshotJob)
    }

    private fun ensureWsConnectedForActivePlayback() {
        val cfgProvider = configProvider ?: return
        if (!attached.get() || SoulbeetCoreProvider.isExplicitlyUnconfigured()) return
        val needConnect = _connectState.value?.connected != true && !isConnectDialActive()
        // Once asked, the core goes on by itself, with pauses that nothing here may cut short.
        val needTransfers = _transferSnapshot.value == null
        if (!needConnect && !needTransfers) return
        appScope.launch(ioDispatcher) {
            if (!attached.get() || SoulbeetCoreProvider.isExplicitlyUnconfigured()) return@launch
            if (!mediaRepository.playbackState.value.isPlaying) return@launch
            val core = coreGetProvider() ?: coreAwaitProvider() ?: return@launch
            if (core.isOfflineOnly()) return@launch
            val cfg = runCatching { cfgProvider() }.getOrNull() ?: return@launch
            if (!cfg.isConfigured || cfg.offlineOnly) return@launch
            if (needConnect) launchConnectWsDial(core, cfg)
            if (needTransfers) launchTransfersWsDial(core, cfg)
        }
    }

    /**
     * Attaches strong, application-scoped Connect and Transfers listeners to [core].
     * Safe to invoke repeatedly; skips re-attaching if already bound to the exact same instance.
     */
    fun attachCore(core: CoreClient) {
        if (isLeaving) return
        attached.set(true)
        registerVolumeObserver()
        networkWatch?.start()
        ensureCommandWorkerRunning()
        val binding = synchronized(attachedCoreLock) {
            if (attachedCoreRef?.get() === core) null else WeakReference(core).also { attachedCoreRef = it }
        }
        if (mediaRepository.playbackState.value.isPlaying) {
            startPeriodicSnapshotPublisher()
        }
        if (binding == null) return

        core.setEventListener(
            object : CoreEventListener {
                override fun onConnectStateChanged(state: FfiConnectState) {
                    synchronized(attachedCoreLock) {
                        if (!attached.get() || attachedCoreRef !== binding) return
                        updateCachedConnectState(state)
                    }
                    moves.listed(state)
                    stopTakenMusic(state)
                    if (!state.connected) losesTheOthers() else if (state.devices.isNotEmpty()) findsTheOthers(state)
                }

                override fun onConnectEvent(event: FfiConnectEvent) {
                    if (!attached.get()) return
                    if (event is FfiConnectEvent.MemberCommand) {
                        receiveMemberCommand(binding, event.command)
                        return
                    }
                    if (event is FfiConnectEvent.PlaybackUpdated) {
                        moves.heard(event.deviceId, event.snapshot)
                    }
                    if (event is FfiConnectEvent.Command && !tvIdle()) {
                        if (event.command == FfiConnectCommand.Pause &&
                            takenMusic.holdsPauseOf(event.fromDeviceId, SystemClock.elapsedRealtime())
                        ) {
                            return
                        }
                        enqueueConnectCommand(event.command, event.fromDeviceId)
                    }
                }

                override fun onSyncCompleted(report: FfiSyncReport) {
                    if (!attached.get()) return
                    mediaRepository.notifyMixesSynced()
                    appScope.launch(mainDispatcher) { controlled.synced() }
                    _events.tryEmit(ConnectControllerEvent.SyncCompleted(report))
                }

                override fun onOutboxDrained(report: FfiDrainReport) {
                    if (!attached.get()) return
                    _events.tryEmit(ConnectControllerEvent.OutboxDrained(report))
                }

                override fun onCacheChanged(stats: FfiCacheStats) {
                    if (attached.get()) _cacheStats.value = stats
                }
            },
        )

        core.setTransferListener(
            object : TransferEventListener {
                override fun onTransfersChanged(snapshot: FfiTransferSnapshot) {
                    if (!attached.get()) return
                    _transferSnapshot.value = snapshot
                }

                override fun onTransferImported(item: String, title: String, batchId: String?) {
                    if (!attached.get()) return
                    _events.tryEmit(ConnectControllerEvent.TransferImported(title))
                }

                override fun onRevisionsSync(
                    serverEpoch: String,
                    revisions: FfiDomainRevisions,
                ) {
                    if (!attached.get()) return
                    val previous = _lastRevisionsSync.value
                    if (previous == null || previous.serverEpoch != serverEpoch ||
                        previous.revisions.settings != revisions.settings
                    ) {
                        refreshHeadlessHistory()
                    }
                    _lastRevisionsSync.value = RevisionsSyncSnapshot(
                        serverEpoch = serverEpoch,
                        revisions = revisions,
                    )
                    _events.tryEmit(ConnectControllerEvent.RevisionsSync(serverEpoch, revisions))
                }

                override fun onDomainChanged(
                    domain: String,
                    rev: ULong,
                    curationPatch: FfiCurationPatch?,
                    resourceId: String?,
                ) {
                    if (!attached.get()) return
                    _pendingDomainRefreshEpoch.update { it + 1L }
                    if (domain == "settings") refreshHeadlessHistory()
                    curationPatch?.let(::applyHeadlessCuration)
                    if (domain == "notifications") {
                        notifyNotificationsChanged()
                        reconcileNotificationsFromDomainChange()
                    }
                    _events.tryEmit(
                        ConnectControllerEvent.DomainChanged(
                            domain = domain,
                            rev = rev,
                            curationPatch = curationPatch,
                            resourceId = resourceId,
                        ),
                    )
                }

                override fun onAcquireAndPlay(event: FfiAcquireAndPlayEvent) {
                    if (!attached.get()) return
                    _events.tryEmit(ConnectControllerEvent.AcquireAndPlay(event))
                }

                override fun onAutoDownload(event: FfiAutoDownloadEvent) {
                    if (!attached.get()) return
                    _events.tryEmit(ConnectControllerEvent.AutoDownload(event))
                }

                override fun onNotificationReceived(notification: FfiUserNotification, rev: ULong) {
                    if (!attached.get()) return
                    handleIncomingNotification(notification, rev)
                }

                override fun onEventsLagged(skipped: ULong) {
                    if (!attached.get()) return
                    _pendingDomainRefreshEpoch.update { it + 1L }
                    notifyNotificationsChanged()
                    _events.tryEmit(ConnectControllerEvent.TransferEventsLagged(skipped))
                }
            },
        )

        core.setLibraryImportsListener(
            object : LibraryImportsListener {
                override fun onLibraryImportsChanged(imports: FfiLibraryImports) {
                    if (attached.get()) _libraryImports.value = imports
                }
            },
        )
    }

    /**
     * Explicitly clears listeners and cancels active WebSocket dial jobs (used on sign-out).
     */
    fun detachAndDisconnect(core: CoreClient? = null) {
        attached.set(false)
        ownDeviceId = ""
        moves.forget()
        arrivals.forget()
        tvConnect?.cancelClaim()
        commandGeneration.incrementAndGet()
        cancelDialJobs()
        stopPeriodicSnapshotPublisher()
        cancelJob(volumeDebounceJob)
        cancelJob(snapshotPublishJob)
        synchronized(commandWorkerLock) {
            cancelJob(commandWorkerJob)
            activeQueueCommand = null
        }
        while (commandChannel.tryReceive().isSuccess) {
            // Drain any stale queued commands from the detached session.
        }
        unregisterVolumeObserver()
        networkWatch?.stop()
        _isConnectingConnectWs.value = false
        _transferSnapshot.value = null
        _libraryImports.value = null
        _lastRevisionsSync.value = null
        _pendingDomainRefreshEpoch.value = 0L
        _pendingNotificationsRefreshEpoch.value = 0L
        val target = synchronized(attachedCoreLock) {
            _connectState.value = null
            val bound = attachedCoreRef?.get()
            if (core == null || bound === core) attachedCoreRef = null
            core ?: bound
        }
        if (target != null) {
            runCatching { target.clearEventListener() }
            runCatching { target.clearTransferListener() }
            runCatching { target.setLibraryImportsListener(null) }
        }
    }

    /** The account signs out. Until [accountLeft] no device and no library gets through to this phone. */
    fun leaveAccount() {
        isLeaving = true
        forgetDevices()
    }

    fun accountLeft() {
        forgetDevices()
        isLeaving = false
    }

    private fun forgetDevices() {
        detachAndDisconnect()
        controlled.forget()
        leftDevices.clear()
        known.forget()
    }

    fun cancelDialJobs(clearConnectState: Boolean = false) {
        cancelJob(connectWsJob)
        connectWsGen.incrementAndGet()
        cancelJob(connectTransfersWsJob)
        _isConnectingConnectWs.value = false
        if (clearConnectState) {
            _connectState.value = null
            _transferSnapshot.value = null
            _lastRevisionsSync.value = null
            _pendingDomainRefreshEpoch.value = 0L
            _pendingNotificationsRefreshEpoch.value = 0L
        }
    }

    private fun handleIncomingNotification(notification: FfiUserNotification, rev: ULong) {
        notifyNotificationsChanged()
        appScope.launch(ioDispatcher) {
            if (!attached.get()) return@launch
            val store = shareNotificationStateStore
            val cached = notification.toCachedSharePayload()
            if (store != null && cached != null) {
                runCatching { store.cachePayload(cached) }
            }
            val batchId = notification.sharePayload?.batchId?.trim().orEmpty()
            val createdAtEpochSec = parseNotificationEpochSec(notification.createdAt) ?: 0L
            val isNew = if (store != null && batchId.isNotEmpty()) {
                runCatching {
                    store.recordIfNew(
                        notificationId = notification.id,
                        batchId = batchId,
                        createdAtEpochSec = createdAtEpochSec,
                    )
                }.getOrDefault(true)
            } else {
                true
            }
            if (!attached.get() || SoulbeetCoreProvider.isExplicitlyUnconfigured()) return@launch
            if (isAppInForegroundProvider()) {
                _events.tryEmit(ConnectControllerEvent.NotificationReceived(notification, rev))
                return@launch
            }
            val notificationsEnabled = if (store != null) {
                runCatching { store.isNotificationsEnabled() }.getOrDefault(false)
            } else {
                true
            }
            val ctx = appContext ?: return@launch
            if (notificationsEnabled && isNew && batchId.isNotEmpty()) {
                val core = coreGetProvider()
                if (core == null || core.isOfflineOnly() || SoulbeetCoreProvider.isExplicitlyUnconfigured()) {
                    return@launch
                }
                val silent = if (store != null) {
                    runCatching { store.shouldSilenceBurstAndRecordAlert() }.getOrDefault(false)
                } else {
                    false
                }
                postSingleShareAction(
                    ctx,
                    notification.id,
                    batchId,
                    notification.title,
                    notification.body,
                    silent,
                )
            }
        }
    }

    private fun reconcileNotificationsFromDomainChange() {
        appScope.launch(ioDispatcher) {
            if (!attached.get() || SoulbeetCoreProvider.isExplicitlyUnconfigured()) return@launch
            val core = coreGetProvider() ?: return@launch
            if (core.isOfflineOnly()) return@launch
            val page = runCatching {
                core.listNotifications(limit = 20u, offset = 0u, unreadOnly = true)
            }.getOrNull() ?: return@launch
            if (!attached.get() || coreGetProvider() == null || SoulbeetCoreProvider.isExplicitlyUnconfigured()) {
                return@launch
            }
            val ctx = appContext ?: return@launch
            val unreadIds = page.items
                .map { it.id.trim() }
                .filter { it.isNotEmpty() }
                .toSet()
            if (ShareNotificationManager.shouldReconcileUnreadPage(
                    unreadCount = page.unreadCount,
                    fetchedUnreadCount = unreadIds.size,
                    unreadOnly = true,
                    nextCursor = page.nextCursor,
                )
            ) {
                runCatching { reconcileNotificationsAction(ctx, unreadIds) }
            }
        }
    }

    fun connectWsIfOnline(
        core: CoreClient,
        cfg: PersistedAppConfig,
        force: Boolean = false,
    ) {
        attachCore(core)
        if (core.isOfflineOnly() || cfg.offlineOnly || !cfg.isConfigured) {
            _isConnectingConnectWs.value = false
            return
        }
        val needConnect = force || _connectState.value?.connected != true
        val needTransfers = force || _transferSnapshot.value?.connected != true
        if (needConnect) {
            launchConnectWsDial(core, cfg, force = force)
        }
        if (needTransfers) {
            launchTransfersWsDial(core, cfg)
        }
    }

    fun launchConnectWsDial(
        core: CoreClient,
        cfg: PersistedAppConfig,
        force: Boolean = false,
    ) {
        attachCore(core)
        ownDeviceId = cfg.deviceId
        if (core.isOfflineOnly() || cfg.offlineOnly || !cfg.isConfigured || tvIdle()) {
            _isConnectingConnectWs.value = false
            return
        }
        if (!force && connectWsJob.get()?.isActive == true) {
            _isConnectingConnectWs.value = true
            return
        }
        cancelJob(connectWsJob)
        val gen = connectWsGen.incrementAndGet()
        _isConnectingConnectWs.value = true
        val job = appScope.launch(start = CoroutineStart.LAZY) {
            try {
                if (tvIdle()) return@launch
                val result = runCatching { core.connectWs(heartbeatIntervalSecs = 30uL) }
                if (connectWsGen.get() != gen || !attached.get()) return@launch
                result.onFailure { err ->
                    android.util.Log.w("SoulbeetConnect", "Failed to connect Soulbeet Connect WebSocket", err)
                    if (force) {
                        _events.tryEmit(
                            ConnectControllerEvent.Notice(
                                words(R.string.player_devices_unreachable),
                                isError = true,
                            ),
                        )
                    }
                }
                refreshConnectState(core, gen)
            } finally {
                if (connectWsGen.get() == gen) {
                    _isConnectingConnectWs.value = false
                }
            }
        }
        if (replaceJobGuarded(connectWsJob, job, requireAttached = true)) {
            job.start()
        } else if (connectWsGen.get() == gen) {
            _isConnectingConnectWs.value = false
        }
    }

    /**
     * Asks for the list of transfers, until it came or the attempt failed. The core keeps one
     * connection for it, which this wakes and never doubles.
     */
    fun launchTransfersWsDial(core: CoreClient, cfg: PersistedAppConfig): Job? {
        attachCore(core)
        if (core.isOfflineOnly() || cfg.offlineOnly || !cfg.isConfigured) return null
        connectTransfersWsJob.get()?.takeIf { it.isActive }?.let { running ->
            askAgainForTransfers(core)
            return running
        }
        val job = appScope.launch(start = CoroutineStart.LAZY) {
            runCatching { core.connectTransfersWs() }.onFailure { err ->
                android.util.Log.w("SoulbeetTransfers", "Failed to connect Transfers WebSocket", err)
            }
            val before = _transferSnapshot.value
            val told = runCatching { core.transferSnapshot() }.getOrNull() ?: return@launch
            // What the listener told of meanwhile is newer.
            if (attached.get()) _transferSnapshot.compareAndSet(before, told)
        }
        if (!replaceJobGuarded(connectTransfersWsJob, job, requireAttached = true)) return null
        job.start()
        return job
    }

    /** The core never dials twice at once. It remembers this until a running attempt is over. */
    private fun askAgainForTransfers(core: CoreClient) {
        appScope.launch { runCatching { core.connectTransfersWs() } }
    }

    private fun askAgainOverNewNetwork() {
        val core = synchronized(attachedCoreLock) { attachedCoreRef?.get() } ?: return
        if (connectTransfersWsJob.get() != null && !core.isOfflineOnly()) askAgainForTransfers(core)
    }

    /** The devices once one is as asked for. Dials when this process has no connection. Null when that takes too long. */
    private suspend fun room(ready: (FfiConnectState) -> Boolean): FfiConnectState? = withTimeoutOrNull(ROOM_MS) {
        if (_connectState.value?.connected != true) {
            val core = coreAwaitProvider() ?: return@withTimeoutOrNull null
            val cfg = configProvider?.invoke() ?: return@withTimeoutOrNull null
            if (core.isOfflineOnly() || cfg.offlineOnly) return@withTimeoutOrNull null
            launchConnectWsDial(core, cfg)
        }
        _connectState.filterNotNull().first { it.connected && ready(it) }
    }

    fun isConnectDialActive(): Boolean = connectWsJob.get()?.isActive == true

    // A listener can report another disconnect even if the cached state looks unchanged.
    internal suspend fun refreshConnectState(core: CoreClient, gen: Long = connectWsGen.get()): FfiConnectState? {
        val before = connectRevision
        val read = runCatching { core.connectState() }.getOrNull()
        return synchronized(attachedCoreLock) {
            if (gen != connectWsGen.get() || before != connectRevision || !attached.get() || attachedCoreRef?.get() !== core) {
                _connectState.value
            } else {
                read?.also(::updateCachedConnectState)
            }
        }
    }

    fun updateCachedConnectState(state: FfiConnectState?): Unit = synchronized(attachedCoreLock) {
        connectRevision++
        val wasConnected = _connectState.value?.connected == true
        _connectState.value = state
        if (state?.connected == true) {
            _isConnectingConnectWs.value = false
            // Also with an empty player: who controls this phone waits for its state.
            if (!wasConnected) scheduleSnapshotPublish(immediate = true)
        }
    }

    fun setConnectingConnectWs(connecting: Boolean) {
        _isConnectingConnectWs.value = connecting
    }

    // =========================================================================
    // Snapshot Construction & Publishing
    // =========================================================================

    fun readSystemVolume(): Pair<Float, Boolean> {
        val playback = mediaRepository.playbackState.value
        if (playback.castName != null) return playback.castVolume to playback.castMuted
        val am = audioManager ?: return 1.0f to false
        return runCatching {
            val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
            val cur = am.getStreamVolume(AudioManager.STREAM_MUSIC).coerceIn(0, max)
            val isMuted = runCatching { am.isStreamMute(AudioManager.STREAM_MUSIC) }.getOrDefault(false) ||
                cur == 0
            if (cur > 0) {
                lastNonZeroVolumeIndex = cur
            }
            val normalized = (cur.toFloat() / max.toFloat()).coerceIn(0f, 1f)
            normalized to isMuted
        }.getOrDefault(1.0f to false)
    }

    fun buildLocalPlaybackSnapshot(
        pb: MediaPlaybackUiState = mediaRepository.playbackState.value,
        positionMs: Long = resolveLocalPlaybackPositionMs(
            bridgeConnected = playbackBridge.isConnected.value,
            bridgePositionMs = playbackBridge.playbackPositionMs.value,
            repositoryPositionMs = pb.positionMs,
        ),
    ): FfiPlaybackSnapshot {
        val (volume, muted) = readSystemVolume()
        lastPublishedVolume = volume
        lastPublishedMuted = muted

        return buildPlaybackSnapshotFromState(
            pb = pb,
            positionMs = positionMs,
            bridgeQueueItems = playbackBridge.queueItems.value,
            volume = volume,
            muted = muted,
            shuffle = playbackBridge.shuffleEnabled.value,
            repeatMode = media3ToConnectRepeatMode(playbackBridge.repeatMode.value),
            endless = pb.endlessEnabled,
        )
    }

    suspend fun sendSetEndless(targetDeviceId: String, enabled: Boolean): Boolean {
        val core = coreGetProvider() ?: return false
        if (core.isOfflineOnly()) return false
        return runCatching {
            core.connectSendCommand(
                targetDeviceId = targetDeviceId,
                command = FfiConnectCommand.SetEndless(enabled = enabled),
            )
        }.isSuccess
    }

    fun scheduleSnapshotPublish(immediate: Boolean = false) {
        if (!attached.get()) return
        val job = appScope.launch(start = CoroutineStart.LAZY) {
            if (!immediate) {
                delay(SNAPSHOT_COALESCE_MS)
            }
            if (!attached.get()) return@launch
            pushPlaybackSnapshotNow()
        }
        if (replaceJobGuarded(snapshotPublishJob, job, requireAttached = true)) {
            job.start()
        }
    }

    suspend fun pushPlaybackSnapshotNow() {
        val core = coreGetProvider() ?: return
        if (core.isOfflineOnly() || _connectState.value?.connected != true) return
        val pb = mediaRepository.playbackState.value
        val receipt = arrivals.answer(
            songId = pb.currentTrackId,
            playing = pb.isPlaying,
            held = !pb.isPlaying && !pb.playWhenReady,
        )
        val snap = buildLocalPlaybackSnapshot(pb).copy(receipt = receipt)
        val volume = if (offersMemberControl(pb)) memberVolume() else null
        runCatching { core.connectUpdateStateForMember(snap, volume) }
    }

    private fun offersMemberControl(pb: MediaPlaybackUiState): Boolean =
        !isLeaving && !tvIdle() && !mediaRepository.inCar.value && !pb.offlineOnly &&
            mediaRepository.clip.value != ClipOverMusic.HOLDS &&
            !pb.pausedBySystem && !pb.isRemoteControlling && playbackBridge.isConnected.value && moves.open.value == null &&
            !mediaRepository.sourceLost && pb.notice == null && !pb.currentTrackId.isNullOrBlank() &&
            pb.queueTrackIds.getOrNull(pb.currentIndex) == pb.currentTrackId &&
            (pb.durationMs <= 0L || pb.positionMs < pb.durationMs) &&
            // A confirmed pause survives rebuffering. Music still trying to start is not paused.
            pb.isPlaying == pb.playWhenReady

    /** Null withdraws the offer. A device with fixed media volume can still play and pause. */
    private fun memberVolume(): Boolean? {
        val audio = audioManager ?: return false
        return runCatching {
            if (audio.mode == AudioManager.MODE_NORMAL) !audio.isVolumeFixed else null
        }.getOrNull()
    }

    /** Never queue behind a handoff, retry on reconnection or cancel the owner's pending music. */
    private fun receiveMemberCommand(binding: WeakReference<CoreClient>, command: FfiMemberCommand) {
        val revision = connectRevision
        val generation = commandGeneration.get()
        val received = SystemClock.elapsedRealtime()
        appScope.launch(mainDispatcher) {
            val core = binding.get() ?: return@launch
            if (SystemClock.elapsedRealtime() - received > MEMBER_COMMAND_MS || !attached.get() ||
                revision != connectRevision || generation != commandGeneration.get() ||
                synchronized(attachedCoreLock) { attachedCoreRef !== binding } ||
                coreGetProvider() !== core || core.isOfflineOnly()
            ) return@launch
            val room = _connectState.value ?: return@launch
            val own = room.snapshots[ownDeviceId]
            if (!room.connected || ownDeviceId.isBlank() || room.activeDeviceId != ownDeviceId ||
                own?.movedAway == true || own?.receipt?.settled == false ||
                moves.question.value != null || mediaRepository.queueComing ||
                synchronized(commandWorkerLock) { activeQueueCommand != null }
            ) return@launch
            val pb = mediaRepository.playbackState.value
            // Under a preview a paused song is still offered, since the server takes no new offer of one.
            if (!offersMemberControl(pb) || mediaRepository.clip.value != ClipOverMusic.NONE || pb.isBuffering || pb.isSeekPending ||
                ControlledPlayer.current.value != null
            ) return@launch
            val canVolume = memberVolume() ?: return@launch
            val matches = memberCommandMatches(
                command, pb.currentTrackId, pb.currentIndex.toULong(), pb.isPlaying,
                pb.durationMs.coerceAtLeast(0L).toULong(), canVolume,
            )
            if (!matches) return@launch
            val applied = try {
                playbackBridge.controlByMember(pb, command.action, ::applyRemoteVolume)
            } catch (e: CancellationException) {
                throw e
            } catch (_: RuntimeException) {
                // A disconnected session or a changed audio route can reject the command.
                false
            }
            if (applied) {
                tvConnect?.remoteAction("", room)
                scheduleSnapshotPublish()
            }
        }
    }

    // =========================================================================
    // Incoming Connect Command Handling (Background-Resilient)
    // =========================================================================

    /** Plays or holds here what another device played, as if it had handed it over. */
    fun takeOver(deviceId: String, music: FfiPlaybackSnapshot, wasAway: Boolean) {
        if (wasAway) takenMusic.take(deviceId, music)
        enqueueConnectCommand(FfiConnectCommand.TransferPlayback(deviceId, music, moveId = null), deviceId)
        arrivals.askedHere()
    }

    /** The device whose music was brought here is back: only one of the two goes on. */
    private fun stopTakenMusic(state: FfiConnectState) {
        val here = mediaRepository.playbackState.value
        when (val after = takenMusic.hear(state, here, SystemClock.elapsedRealtime())) {
            is TakenMusic.AfterReturn.PauseThere -> appScope.launch(ioDispatcher) {
                runCatching { coreGetProvider()?.connectSendCommand(after.deviceId, FfiConnectCommand.Pause) }
            }
            TakenMusic.AfterReturn.PauseHere -> enqueueConnectCommand(FfiConnectCommand.Pause)
            null -> Unit
        }
    }

    private suspend fun handleConnectCommand(queued: QueuedConnectCommand) {
        if (tvIdle()) return
        val cmd = queued.command
        val generation = queued.generation
        try {
            when (cmd) {
                is FfiConnectCommand.Play -> {
                    playbackBridge.play()
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.Pause -> {
                    playbackBridge.pause()
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.TogglePlay -> {
                    playbackBridge.togglePlayPause()
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.Next -> {
                    playbackBridge.skipNext()
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.Previous -> {
                    playbackBridge.skipPrevious()
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.Seek -> {
                    playbackBridge.seekTo(cmd.positionMs.toLong().coerceAtLeast(0L))
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.SetVolume -> {
                    withContext(mainDispatcher) { applyRemoteVolume(cmd.volume) }
                    scheduleSnapshotPublish(immediate = true)
                }
                is FfiConnectCommand.SetMute -> {
                    withContext(mainDispatcher) { applyRemoteMute(cmd.muted) }
                    scheduleSnapshotPublish(immediate = true)
                }
                is FfiConnectCommand.SetShuffle -> {
                    playbackBridge.setShuffleEnabled(cmd.enabled)
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.SetRepeat -> {
                    playbackBridge.setRepeatMode(connectToMedia3RepeatMode(cmd.mode))
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.SetEndless -> {
                    playbackBridge.setEndlessEnabled(cmd.enabled)
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.JumpToQueueIndex -> {
                    playbackBridge.playQueueIndex(cmd.index.toInt().coerceAtLeast(0))
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.RemoveFromQueue -> {
                    playbackBridge.removeQueueItemAt(cmd.index.toInt().coerceAtLeast(0), cmd.songId)
                    scheduleSnapshotPublish()
                }
                is FfiConnectCommand.EnqueueNext -> {
                    val copies = cmd.takenOut?.toInt() ?: 0
                    val rest = withContext(mainDispatcher) {
                        cmd.songIds.filterNot { copies > 0 && playbackBridge.bringBack(it, copies) }
                    }
                    if (rest.size < cmd.songIds.size) scheduleSnapshotPublish()
                    editRemoteQueue(rest, generation, playbackBridge::enqueueNext)
                }
                is FfiConnectCommand.EnqueueLast -> {
                    editRemoteQueue(cmd.songIds, generation, playbackBridge::enqueueLast)
                }
                is FfiConnectCommand.ReplaceUpcoming -> {
                    mediaRepository.whileQueueComes {
                        editRemoteQueue(cmd.songIds, generation, playbackBridge::replaceUpcoming)
                    }
                }
                is FfiConnectCommand.LoadQueue -> {
                    mediaRepository.whileQueueComes {
                        applyIncomingConnectQueue(
                            songIds = cmd.songIds,
                            startIndex = cmd.startIndex.toInt(),
                            startPositionMs = cmd.startPositionMs.toLong(),
                            autoPlay = cmd.autoplay,
                            sourceLabel = null,
                            queued = queued,
                        )
                    }
                }
                is FfiConnectCommand.TransferPlayback -> {
                    val snap = cmd.snapshot
                    val (ids, startIndex) = when {
                        snap.queueSongIds.isNotEmpty() -> snap.queueSongIds to snap.queueIndex.toInt()
                        snap.queueTracks.isNotEmpty() -> snap.queueTracks.map { it.songId } to
                            (activeRemoteQueueRow(snap) ?: 0)
                        else -> listOfNotNull(snap.songId) to 0
                    }
                    val startPositionMs = arrivingMusicStartsAtMs(snap, cmd.moveId, System.currentTimeMillis()).toLong()
                    mediaRepository.whileQueueComes {
                        applyIncomingConnectQueue(
                            songIds = ids,
                            startIndex = startIndex,
                            startPositionMs = startPositionMs,
                            autoPlay = snap.isPlaying,
                            sourceLabel = null,
                            fallbackItems = snap.queueTracks,
                            fallbackSnapshot = snap,
                            activeSongId = snap.songId,
                            activeIsPendingDiscovery = snap.isPendingDiscovery,
                            shuffle = snap.shuffle,
                            repeatMode = connectToMedia3RepeatMode(snap.repeatMode),
                            endless = snap.endless,
                            queued = queued,
                        )
                    }
                }
            }
            // The server also sends Pause to an already paused TV when another device starts.
            // Queue replacements provide their own feedback only after they reach the player.
            if (cmd !is FfiConnectCommand.TransferPlayback && cmd !is FfiConnectCommand.LoadQueue &&
                !(cmd is FfiConnectCommand.Pause && queued.tvWasIdle)
            ) {
                tvConnect?.remoteAction(queued.sender, _connectState.value)
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (e: Exception) {
            android.util.Log.w("SoulbeetConnect", "Failed handling Connect command $cmd", e)
        }
    }

    private fun applyRemoteVolume(volume: Float) {
        if (mediaRepository.playbackState.value.castName != null) return mediaRepository.castVolume(volume)
        val am = audioManager ?: return
        val clamped = volume.takeIf { it.isFinite() }?.coerceIn(0f, 1f) ?: 1.0f
        runCatching {
            val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
            val targetIndex = (clamped * max).roundToInt().coerceIn(0, max)
            if (targetIndex > 0) {
                lastNonZeroVolumeIndex = targetIndex
                val isMuted = runCatching { am.isStreamMute(AudioManager.STREAM_MUSIC) }.getOrDefault(false)
                if (isMuted) {
                    runCatching { am.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_UNMUTE, 0) }
                }
            }
            am.setStreamVolume(AudioManager.STREAM_MUSIC, targetIndex, 0)
        }
    }

    private fun applyRemoteMute(muted: Boolean) {
        if (mediaRepository.playbackState.value.castName != null) return mediaRepository.castMute(muted)
        val am = audioManager ?: return
        runCatching {
            val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
            val cur = am.getStreamVolume(AudioManager.STREAM_MUSIC).coerceIn(0, max)
            if (muted) {
                if (cur > 0) {
                    lastNonZeroVolumeIndex = cur
                }
                val muteResult = runCatching {
                    am.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_MUTE, 0)
                }
                if (muteResult.isFailure) {
                    am.setStreamVolume(AudioManager.STREAM_MUSIC, 0, 0)
                }
            } else {
                runCatching {
                    am.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_UNMUTE, 0)
                }
                val afterUnmute = am.getStreamVolume(AudioManager.STREAM_MUSIC)
                if (afterUnmute == 0) {
                    val restore = lastNonZeroVolumeIndex
                        .takeIf { it in 1..max }
                        ?: (max * 0.5f).roundToInt().coerceIn(1, max)
                    am.setStreamVolume(AudioManager.STREAM_MUSIC, restore, 0)
                }
            }
        }
    }

    private fun collectKnownRemoteQueueItems(): List<FfiConnectQueueItem> {
        val state = _connectState.value ?: return emptyList()
        val seen = LinkedHashMap<String, FfiConnectQueueItem>()
        state.snapshots.values.forEach { snap ->
            snap.queueTracks.forEach { item ->
                if (item.songId.isNotBlank()) seen.putIfAbsent(item.songId, item)
            }
            val sid = snap.songId
            if (!sid.isNullOrBlank() && !seen.containsKey(sid)) {
                seen[sid] = FfiConnectQueueItem(
                    songId = sid,
                    title = snap.title.orEmpty(),
                    artist = snap.artist.orEmpty(),
                    album = snap.album.orEmpty(),
                    coverArtId = snap.coverArtId,
                    durationMs = snap.durationMs,
                )
            }
        }
        state.devices.mapNotNull { it.snapshot }.forEach { snap ->
            snap.queueTracks.forEach { item ->
                if (item.songId.isNotBlank()) seen.putIfAbsent(item.songId, item)
            }
        }
        return seen.values.toList()
    }

    private suspend fun editRemoteQueue(
        songIds: List<String>,
        expectedGeneration: Long,
        edit: (List<FfiTrack>, Set<String>, String?) -> Unit,
    ) {
        if (commandGeneration.get() != expectedGeneration) return
        val cleaned = songIds.map { it.trim() }.filter { it.isNotEmpty() }
        if (cleaned.isEmpty()) return
        val core = coreAwaitProvider() ?: return
        if (commandGeneration.get() != expectedGeneration) return
        val knownFallbacks = collectKnownRemoteQueueItems()
        val tracks = withContext(ioDispatcher) {
            hydrateConnectTracks(
                core = core,
                songIds = cleaned,
                fallbackItems = knownFallbacks,
                syncMissingForPlayback = { commandGeneration.get() == expectedGeneration },
            )
        }
        if (tracks.isEmpty() || commandGeneration.get() != expectedGeneration) return
        val offlineIds = withContext(ioDispatcher) {
            runCatching { core.listOfflineTracks().mapTo(HashSet()) { it.trackId } }
                .getOrDefault(emptySet())
        }
        if (commandGeneration.get() != expectedGeneration) return
        var applied = false
        withContext(mainDispatcher) {
            if (tvIdle() || commandGeneration.get() != expectedGeneration) return@withContext
            edit(tracks, offlineIds, null)
            applied = true
        }
        if (!applied || commandGeneration.get() != expectedGeneration) return
        scheduleSnapshotPublish()
    }

    private suspend fun applyIncomingConnectQueue(
        songIds: List<String>,
        startIndex: Int,
        startPositionMs: Long,
        autoPlay: Boolean,
        sourceLabel: String?,
        fallbackItems: List<FfiConnectQueueItem> = emptyList(),
        fallbackSnapshot: FfiPlaybackSnapshot? = null,
        activeSongId: String? = null,
        activeIsPendingDiscovery: Boolean = false,
        shuffle: Boolean? = null,
        repeatMode: Int? = null,
        endless: Boolean? = null,
        queued: QueuedConnectCommand,
    ) {
        val expectedGeneration = queued.generation
        val transferredFrom = (queued.command as? FfiConnectCommand.TransferPlayback)?.fromDeviceId
        if (commandGeneration.get() != expectedGeneration) return
        val resolved = resolveCleanedQueueAndStartIndex(
            rawIds = songIds,
            startIndex = startIndex,
            activeSongId = activeSongId,
            queueEndless = fallbackSnapshot?.queueEndless.orEmpty(),
        )
        if (resolved.cleanedIds.isEmpty()) return
        val core = coreAwaitProvider() ?: return
        if (commandGeneration.get() != expectedGeneration) return
        val combinedFallbacks = if (fallbackItems.isNotEmpty()) {
            fallbackItems + collectKnownRemoteQueueItems()
        } else {
            collectKnownRemoteQueueItems()
        }
        val tracks = withContext(ioDispatcher) {
            hydrateConnectTracks(
                core = core,
                songIds = resolved.cleanedIds,
                fallbackItems = combinedFallbacks,
                fallbackActiveSnapshot = fallbackSnapshot,
                activeSongId = activeSongId ?: resolved.targetSongId,
                activeIndex = resolved.resolvedStartIndex,
                activeIsPendingDiscovery = activeIsPendingDiscovery,
                syncMissingForPlayback = { commandGeneration.get() == expectedGeneration },
            )
        }
        if (tracks.isEmpty() || commandGeneration.get() != expectedGeneration) return
        val offlineIds = withContext(ioDispatcher) {
            runCatching { core.listOfflineTracks().mapTo(HashSet()) { it.trackId } }
                .getOrDefault(emptySet())
        }
        if (commandGeneration.get() != expectedGeneration) return
        val resolvedTrackIndex = resolved.resolvedStartIndex
            .takeIf { idx ->
                idx in tracks.indices &&
                    (resolved.targetSongId == null || tracks[idx].id == resolved.targetSongId)
            }
            ?: resolved.targetSongId?.let { target ->
                tracks.indexOfFirst { it.id == target }.takeIf { it >= 0 }
            }
            ?: resolved.resolvedStartIndex.coerceIn(0, tracks.lastIndex)

        var applied = false
        withContext(mainDispatcher) {
            if (tvIdle() || commandGeneration.get() != expectedGeneration) return@withContext
            if (endless == false) {
                playbackBridge.setEndlessEnabled(false)
            }
            val starts = autoPlay && !(transferredFrom != null && arrivals.holds())
            playbackBridge.playQueueAtPosition(
                tracks = tracks,
                startIndex = resolvedTrackIndex,
                startPositionMs = startPositionMs.coerceAtLeast(0L),
                autoPlay = starts,
                offlineIds = offlineIds,
                sourceLabel = sourceLabel,
                shuffle = shuffle,
                repeatMode = repeatMode,
                isAlbumContext = AutoBrowseTree.inferAlbumContext(tracks),
                queueEndless = resolved.queueEndless,
                continuation = if (transferredFrom != null && tracks[resolvedTrackIndex].id == (activeSongId ?: resolved.targetSongId)) {
                    PlaybackContinuation(fallbackSnapshot?.activePlay, activeIsPendingDiscovery)
                } else null,
            )
            if (endless == true) {
                playbackBridge.setEndlessEnabled(true)
            }
            applied = true
            queued.tvClaim?.complete(Unit)
            tvConnect?.remoteAction(
                sender = transferredFrom ?: queued.sender,
                state = _connectState.value,
                action = if (transferredFrom != null) TvConnectAction.TRANSFER else TvConnectAction.LOAD_QUEUE,
                started = queued.tvWasIdle && starts,
            )
        }
        if (!applied || commandGeneration.get() != expectedGeneration) return
        _events.tryEmit(
            ConnectControllerEvent.PlaybackHandedOffLocally(
                queueIds = tracks.map { it.id },
                sourceLabel = sourceLabel,
            ),
        )
        scheduleSnapshotPublish()
    }

    companion object {
        private const val ACTION_VOLUME_CHANGED = "android.media.VOLUME_CHANGED_ACTION"
        private const val ACTION_STREAM_MUTE_CHANGED = "android.media.STREAM_MUTE_CHANGED_ACTION"
        private const val EXTRA_VOLUME_STREAM_TYPE = "android.media.EXTRA_VOLUME_STREAM_TYPE"
        private const val PERIODIC_SNAPSHOT_INTERVAL_MS = 5_000L
        private const val VOLUME_DEBOUNCE_MS = 200L
        private const val SNAPSHOT_COALESCE_MS = 120L
        private const val MEMBER_COMMAND_MS = 2_000L
        private const val ROOM_MS = 4_000L
        const val MAX_QUEUE_SONG_IDS = 500
        const val MAX_QUEUE_TRACKS = 100
    }
}

internal data class ResolvedConnectQueueIds(
    val cleanedIds: List<String>,
    val resolvedStartIndex: Int,
    val targetSongId: String?,
    val queueEndless: List<Boolean> = emptyList(),
)

/**
 * Strips blank IDs from [rawIds] while preserving the exact track referenced by [startIndex]
 * (resolved BEFORE blank filtering) or falling back to [activeSongId] when the raw slot is blank.
 */
internal fun resolveCleanedQueueAndStartIndex(
    rawIds: List<String>,
    startIndex: Int,
    activeSongId: String? = null,
    queueEndless: List<Boolean> = emptyList(),
): ResolvedConnectQueueIds {
    val trimmed = rawIds.map { it.trim() }
    val targetAtRawIndex = trimmed.getOrNull(startIndex)?.takeIf { it.isNotEmpty() }
    val targetSongId = targetAtRawIndex ?: activeSongId?.trim()?.takeIf { it.isNotEmpty() }

    val cleaned = ArrayList<String>(trimmed.size)
    val origins = ArrayList<Boolean>(trimmed.size)
    var indexMatchingRawPos: Int? = null
    trimmed.forEachIndexed { rawIdx, id ->
        if (id.isNotEmpty()) {
            val newIdx = cleaned.size
            cleaned.add(id)
            origins.add(queueEndless.size == rawIds.size && queueEndless[rawIdx])
            if (rawIdx == startIndex) {
                indexMatchingRawPos = newIdx
            }
        }
    }
    if (cleaned.isEmpty()) {
        return ResolvedConnectQueueIds(emptyList(), 0, null)
    }
    val resolvedIndex = indexMatchingRawPos
        ?: targetSongId?.let { target -> cleaned.indexOf(target).takeIf { it >= 0 } }
        ?: startIndex.coerceIn(0, cleaned.lastIndex)
    val clampedIndex = resolvedIndex.coerceIn(0, cleaned.lastIndex)
    return ResolvedConnectQueueIds(
        cleanedIds = cleaned,
        queueEndless = origins,
        resolvedStartIndex = clampedIndex,
        targetSongId = targetSongId ?: cleaned[clampedIndex],
    )
}

internal fun media3ToConnectRepeatMode(repeatMode: Int): FfiConnectRepeatMode =
    when (repeatMode) {
        Player.REPEAT_MODE_ALL -> FfiConnectRepeatMode.ALL
        Player.REPEAT_MODE_ONE -> FfiConnectRepeatMode.ONE
        else -> FfiConnectRepeatMode.OFF
    }

internal fun connectToMedia3RepeatMode(mode: FfiConnectRepeatMode): Int =
    when (mode) {
        FfiConnectRepeatMode.ALL -> Player.REPEAT_MODE_ALL
        FfiConnectRepeatMode.ONE -> Player.REPEAT_MODE_ONE
        FfiConnectRepeatMode.OFF -> Player.REPEAT_MODE_OFF
    }

internal data class QueueWindowSlice<T>(
    val items: List<T>,
    val offset: Int,
)

/**
 * Slices a window of up to [maxItems] items around [currentIndex], biasing slightly forward so
 * sibling devices see recent context plus plenty of Up Next tracks, and returns both the slice and
 * its 0-based starting offset in [items].
 */
internal fun <T> buildQueueWindow(
    items: List<T>,
    currentIndex: Int,
    maxItems: Int,
): QueueWindowSlice<T> {
    if (items.isEmpty() || maxItems <= 0) return QueueWindowSlice(emptyList(), 0)
    if (items.size <= maxItems) return QueueWindowSlice(items, 0)
    val clampedIdx = currentIndex.coerceIn(0, items.lastIndex)
    val lookbehind = (maxItems / 5).coerceAtLeast(1)
    var start = (clampedIdx - lookbehind).coerceAtLeast(0)
    if (start + maxItems > items.size) {
        start = (items.size - maxItems).coerceAtLeast(0)
    }
    val end = (start + maxItems).coerceAtMost(items.size)
    return QueueWindowSlice(items.subList(start, end), start)
}

/**
 * Slices a window of up to [maxItems] queue items around [currentIndex], biasing slightly forward
 * so sibling devices see recent context plus plenty of Up Next tracks.
 */
internal fun sliceQueueWindow(
    items: List<FfiConnectQueueItem>,
    currentIndex: Int,
    maxItems: Int = SoulbeetConnectController.MAX_QUEUE_TRACKS,
): List<FfiConnectQueueItem> = buildQueueWindow(items, currentIndex, maxItems).items

/**
 * Resolves the authoritative local playback position in milliseconds.
 * Prefers [bridgePositionMs] (including `0L` after seek-to-start or track change) whenever the
 * MediaController bridge is connected, falling back to [repositoryPositionMs] only when detached.
 */
internal fun resolveLocalPlaybackPositionMs(
    bridgeConnected: Boolean,
    bridgePositionMs: Long,
    repositoryPositionMs: Long,
): Long = if (bridgeConnected && bridgePositionMs >= 0L) {
    bridgePositionMs
} else {
    repositoryPositionMs.coerceAtLeast(0L)
}

/**
 * Builds an [FfiPlaybackSnapshot] from local playback state with accurate windowing and offsets
 * (`queueWindowStart` for `queueSongIds` > 500 and `queueTracksOffset` for `queueTracks` > 100).
 */
internal fun buildPlaybackSnapshotFromState(
    pb: MediaPlaybackUiState,
    positionMs: Long,
    bridgeQueueItems: List<FfiConnectQueueItem>,
    volume: Float,
    muted: Boolean,
    shuffle: Boolean,
    repeatMode: FfiConnectRepeatMode,
    nowMs: Long = System.currentTimeMillis(),
    endless: Boolean = pb.endlessEnabled,
): FfiPlaybackSnapshot {
    val fullQueueIds = if (pb.queueTrackIds.isNotEmpty()) {
        pb.queueTrackIds
    } else {
        bridgeQueueItems.map { it.songId }
    }
    val trueIndex = if (fullQueueIds.isEmpty()) {
        0
    } else {
        pb.currentIndex.coerceIn(0, fullQueueIds.lastIndex)
    }

    val idWindow = buildQueueWindow(
        items = fullQueueIds,
        currentIndex = trueIndex,
        maxItems = SoulbeetConnectController.MAX_QUEUE_SONG_IDS,
    )
    val relativeQueueIndex = if (idWindow.items.isEmpty()) {
        0
    } else {
        (trueIndex - idWindow.offset).coerceIn(0, idWindow.items.lastIndex)
    }

    val (windowedTracks, tracksOffset) = when {
        bridgeQueueItems.isNotEmpty() -> {
            val trackWindow = buildQueueWindow(
                items = bridgeQueueItems,
                currentIndex = trueIndex,
                maxItems = SoulbeetConnectController.MAX_QUEUE_TRACKS,
            )
            trackWindow.items to trackWindow.offset
        }
        !pb.currentTrackId.isNullOrBlank() -> {
            listOf(
                FfiConnectQueueItem(
                    songId = pb.currentTrackId!!,
                    title = pb.title,
                    artist = pb.artist,
                    album = pb.album,
                    coverArtId = pb.coverArtId,
                    durationMs = pb.durationMs.coerceAtLeast(0L).toULong(),
                ),
            ) to trueIndex
        }
        else -> emptyList<FfiConnectQueueItem>() to 0
    }

    return FfiPlaybackSnapshot(
        songId = pb.currentTrackId,
        title = pb.title.takeIf { it.isNotBlank() },
        artist = pb.artist.takeIf { it.isNotBlank() },
        album = pb.album.takeIf { it.isNotBlank() },
        coverArtId = pb.coverArtId,
        // Pause on the other device ends an attempt too.
        isPlaying = pb.isPlaying || pb.notice == PlaybackNotice.Trying || pb.notice == PlaybackNotice.Retrying,
        positionMs = positionMs.coerceAtLeast(0L).toULong(),
        durationMs = pb.durationMs.coerceAtLeast(0L).toULong(),
        queueSongIds = idWindow.items,
        queueEndless = idWindow.items.mapIndexed { slot, id ->
            val meta = pb.queueTrackMetas.getOrNull(idWindow.offset + slot)
            meta != null && meta.trackId == id && meta.isEndless
        },
        queueIndex = relativeQueueIndex.toUInt(),
        queueWindowStart = idWindow.offset.toUInt(),
        volume = volume.takeIf { it.isFinite() }?.coerceIn(0f, 1f) ?: 1.0f,
        isPendingDiscovery = pb.isPendingDiscovery,
        starred = pb.isStarred.takeIf { !pb.currentTrackId.isNullOrBlank() },
        rating = pb.userRating.coerceIn(0, 5).toUByte().takeIf { !pb.currentTrackId.isNullOrBlank() },
        activePlay = pb.activePlay?.takeIf { it.songId == pb.currentTrackId },
        updatedAtUnix = nowMs / 1_000L,
        updatedAtMs = nowMs,
        shuffle = shuffle,
        repeatMode = repeatMode,
        muted = muted,
        queueTracks = windowedTracks,
        queueTracksOffset = tracksOffset.toUInt(),
        endless = endless,
    )
}

/**
 * Returns the sender's true 0-based active index in its full queue (`queueWindowStart + queueIndex`).
 */
internal fun trueQueueIndex(snapshot: FfiPlaybackSnapshot): Int {
    val sum = snapshot.queueWindowStart.toLong() + snapshot.queueIndex.toLong()
    return sum.coerceIn(0L, Int.MAX_VALUE.toLong()).toInt()
}

/**
 * Returns the 0-based starting offset of the rendered remote queue (`queueTracksOffset` when
 * rendering `queueTracks`, otherwise `queueWindowStart`).
 */
internal fun remoteQueueBaseOffset(snapshot: FfiPlaybackSnapshot): Int =
    if (snapshot.queueTracks.isNotEmpty()) {
        snapshot.queueTracksOffset.toInt()
    } else {
        snapshot.queueWindowStart.toInt()
    }

/**
 * Returns the 0-based active row inside the rendered remote queue (`queueTracks` when non-empty,
 * otherwise `queueSongIds`), or `null` when the active track falls outside the rendered window.
 */
internal fun activeRemoteQueueRow(snapshot: FfiPlaybackSnapshot): Int? {
    val trueIdx = trueQueueIndex(snapshot)
    val (baseOffset, size) = if (snapshot.queueTracks.isNotEmpty()) {
        snapshot.queueTracksOffset.toInt() to snapshot.queueTracks.size
    } else {
        snapshot.queueWindowStart.toInt() to snapshot.queueSongIds.size
    }
    val row = trueIdx - baseOffset
    return row.takeIf { it in 0 until size }
}

/**
 * Maps a 0-based row in the rendered remote queue to the remote device's true 0-based queue index
 * for `JumpToQueueIndex` and `RemoveFromQueue`.
 */
internal fun remoteQueueIndexForRow(snapshot: FfiPlaybackSnapshot, row: Int): UInt {
    val safeRow = row.coerceAtLeast(0).toLong()
    val baseOffset = remoteQueueBaseOffset(snapshot).coerceAtLeast(0).toLong()
    return (baseOffset + safeRow).coerceAtMost(UInt.MAX_VALUE.toLong()).toUInt()
}

/**
 * Smoothly interpolates a remote device's [FfiPlaybackSnapshot] position at [nowMs].
 * Guards against cross-device wall clock skew by falling back to [receivedAtWallMs] if the
 * snapshot's reported timestamp differs from local wall clock by more than 5 seconds.
 */
internal fun interpolateSnapshotPositionMs(
    snapshot: FfiPlaybackSnapshot,
    nowMs: Long,
    receivedAtWallMs: Long? = null,
): Long {
    val basePos = snapshot.positionMs.toLong().coerceAtLeast(0L)
    val duration = snapshot.durationMs.toLong().coerceAtLeast(0L)
    if (!snapshot.isPlaying) {
        return if (duration > 0L) basePos.coerceAtMost(duration) else basePos
    }
    val reportedTs = when {
        snapshot.updatedAtMs > 0L -> snapshot.updatedAtMs
        snapshot.updatedAtUnix > 0L -> snapshot.updatedAtUnix * 1_000L
        else -> 0L
    }
    val anchorMs = when {
        reportedTs > 0L && (receivedAtWallMs == null || abs(receivedAtWallMs - reportedTs) <= 5_000L) ->
            reportedTs
        receivedAtWallMs != null -> receivedAtWallMs
        reportedTs > 0L -> reportedTs
        else -> nowMs
    }
    val elapsed = (nowMs - anchorMs).coerceAtLeast(0L)
    val interpolated = basePos + elapsed
    return if (duration > 0L) interpolated.coerceAtMost(duration) else interpolated
}

/**
 * Hydrates incoming Connect track IDs using local SQLite first, then falling back to
 * [fallbackItems] (`snapshot.queueTracks`), [fallbackActiveSnapshot], and finally minimal
 * streamable [FfiTrack] stubs so tracks not yet synced to local SQLite are never silently dropped.
 */
internal suspend fun hydrateConnectTracks(
    core: CoreClient,
    songIds: List<String>,
    fallbackItems: List<FfiConnectQueueItem>,
    fallbackActiveSnapshot: FfiPlaybackSnapshot? = null,
    activeSongId: String? = null,
    activeIndex: Int = 0,
    activeIsPendingDiscovery: Boolean = false,
    syncMissingForPlayback: (() -> Boolean)? = null,
): List<FfiTrack> {
    if (songIds.isEmpty()) return emptyList()
    val localById = runCatching { core.getTracksByIds(songIds) }
        .getOrDefault(emptyList())
        .associateByTo(HashMap()) { it.id }

    // Media3 resolves each playable item from SQLite again. Persist new songs before
    // handing it the queue, without synchronizing songs just to display a remote queue.
    if (syncMissingForPlayback != null && !core.isOfflineOnly()) {
        val missing = songIds.distinct().filterNot(localById::containsKey)
        for ((batch, ids) in missing.chunked(6).withIndex()) {
            if (!syncMissingForPlayback()) return emptyList()
            // A previous song sync may already have populated its entire album.
            if (batch > 0) core.getTracksByIds(ids).associateByTo(localById) { it.id }
            val fetched = coroutineScope {
                ids.filterNot(localById::containsKey).map { id ->
                    async {
                        try {
                            core.syncSongById(id)
                        } catch (e: CancellationException) {
                            throw e
                        } catch (_: Exception) {
                            null
                        }
                    }
                }.awaitAll()
            }
            fetched.filterNotNull().associateByTo(localById) { it.id }
        }
    }

    val fallbackById = LinkedHashMap<String, FfiConnectQueueItem>()
    for (item in fallbackItems) {
        if (item.songId.isNotBlank()) {
            fallbackById.putIfAbsent(item.songId, item)
        }
    }

    val validActiveIdx = activeIndex.takeIf { it in songIds.indices }
    return songIds.mapIndexed { idx, id ->
        val isActiveMatch = validActiveIdx != null && idx == validActiveIdx &&
            (activeSongId.isNullOrBlank() || activeSongId == id)
        val local = localById[id]
        if (local != null) {
            if (activeIsPendingDiscovery && isActiveMatch && !local.isDiscovery) {
                local.copy(isDiscovery = true)
            } else {
                local
            }
        } else {
            val queueItem = fallbackItems.getOrNull(idx)?.takeIf { it.songId == id }
                ?: fallbackById[id]
            val snapMatch = fallbackActiveSnapshot?.takeIf { it.songId == id }
            when {
                queueItem != null -> buildFallbackFfiTrack(
                    songId = id,
                    title = queueItem.title.ifBlank { snapMatch?.title.orEmpty().ifBlank { "Track" } },
                    artist = queueItem.artist.ifBlank { snapMatch?.artist.orEmpty() },
                    album = queueItem.album.ifBlank { snapMatch?.album.orEmpty() },
                    coverArtId = queueItem.coverArtId?.takeIf { it.isNotBlank() }
                        ?: snapMatch?.coverArtId?.takeIf { it.isNotBlank() }
                        ?: id,
                    durationMs = queueItem.durationMs.takeIf { it > 0uL } ?: (snapMatch?.durationMs ?: 0uL),
                    isDiscovery = activeIsPendingDiscovery && isActiveMatch,
                )
                snapMatch != null -> buildFallbackFfiTrack(
                    songId = id,
                    title = snapMatch.title.orEmpty().ifBlank { "Track" },
                    artist = snapMatch.artist.orEmpty(),
                    album = snapMatch.album.orEmpty(),
                    coverArtId = snapMatch.coverArtId?.takeIf { it.isNotBlank() } ?: id,
                    durationMs = snapMatch.durationMs,
                    isDiscovery = snapMatch.isPendingDiscovery || (activeIsPendingDiscovery && isActiveMatch),
                )
                else -> buildFallbackFfiTrack(
                    songId = id,
                    title = "Track",
                    artist = "",
                    album = "",
                    coverArtId = id,
                    durationMs = 0uL,
                    isDiscovery = activeIsPendingDiscovery && isActiveMatch,
                )
            }
        }
    }
}

/** A song without a row on this phone. Its heart and rating are placeholders: they are not known. */
internal fun buildFallbackFfiTrack(
    songId: String,
    title: String,
    artist: String,
    album: String,
    coverArtId: String?,
    durationMs: ULong,
    isDiscovery: Boolean = false,
): FfiTrack = FfiTrack(
    id = songId,
    title = title.ifBlank { "Track" },
    artistId = null,
    artistName = artist,
    albumId = null,
    albumName = album,
    trackNumber = null,
    discNumber = null,
    durationSecs = (durationMs / 1_000uL).toLong(),
    year = null,
    genre = null,
    bitRate = null,
    suffix = null,
    contentType = null,
    sizeBytes = null,
    coverArtId = coverArtId?.takeIf { it.isNotBlank() } ?: songId,
    path = null,
    starred = false,
    userRating = 0L,
    playCount = 0L,
    lastPlayedAt = null,
    musicbrainzId = null,
    isDiscovery = isDiscovery,
    rgTrackGain = null,
    rgAlbumGain = null,
    rgTrackPeak = null,
    rgAlbumPeak = null,
    updatedAt = 0L,
)
