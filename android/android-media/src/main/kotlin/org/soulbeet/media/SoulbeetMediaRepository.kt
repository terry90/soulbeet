package org.soulbeet.media

import androidx.media3.common.Player
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.soulbeet.core.FfiActiveDiscoveryPlay
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.corebindings.CoreClient
import java.util.concurrent.atomic.AtomicLong
import java.util.Locale

const val ENDLESS_FEEL_TIGHT: String = "tight"
const val ENDLESS_FEEL_BALANCED: String = "balanced"
const val ENDLESS_FEEL_ADVENTUROUS: String = "adventurous"

const val DEFAULT_ENDLESS_BATCH_SIZE: Int = 5
const val MIN_ENDLESS_BATCH_SIZE: Int = 1
const val MAX_ENDLESS_BATCH_SIZE: Int = 20

const val DEFAULT_ENDLESS_TRIGGER_REMAINING: Int = 2
const val MIN_ENDLESS_TRIGGER_REMAINING: Int = 1
const val MAX_ENDLESS_TRIGGER_REMAINING: Int = 10

fun normalizeEndlessFeelKey(raw: String?): String = when (raw?.trim()?.lowercase(Locale.ROOT)) {
    ENDLESS_FEEL_TIGHT -> ENDLESS_FEEL_TIGHT
    ENDLESS_FEEL_ADVENTUROUS -> ENDLESS_FEEL_ADVENTUROUS
    else -> ENDLESS_FEEL_BALANCED
}

fun parseEndlessFeel(raw: String?): FfiEndlessFeel = when (normalizeEndlessFeelKey(raw)) {
    ENDLESS_FEEL_TIGHT -> FfiEndlessFeel.TIGHT
    ENDLESS_FEEL_ADVENTUROUS -> FfiEndlessFeel.ADVENTUROUS
    else -> FfiEndlessFeel.BALANCED
}

fun endlessFeelToKey(feel: FfiEndlessFeel): String = when (feel) {
    FfiEndlessFeel.TIGHT -> ENDLESS_FEEL_TIGHT
    FfiEndlessFeel.BALANCED -> ENDLESS_FEEL_BALANCED
    FfiEndlessFeel.ADVENTUROUS -> ENDLESS_FEEL_ADVENTUROUS
}

/**
 * Per-slot queue metadata mirrored from ExoPlayer's `MediaItem.mediaMetadata.extras` so the
 * Queue Sheet can partition manual Up Next tracks from Endless tracks and display reason pills.
 */
data class QueueTrackMeta(
    val trackId: String,
    val isEndless: Boolean = false,
    val reasonLabel: String? = null,
    val durationMs: Long = 0L,
)

/**
 * Shared immutable UI & session playback snapshot consumed by both [SoulbeetMediaLibraryService]
 * (Android Auto) and PR 4B's Jetpack Compose `:app` (mini-player, full-screen Now Playing, queue).
 */
data class MediaPlaybackUiState(
    val currentTrackId: String? = null,
    val title: String = "",
    val artist: String = "",
    val album: String = "",
    val coverArtId: String? = null,
    val isPlaying: Boolean = false,
    val playWhenReady: Boolean = false,
    val isBuffering: Boolean = false,
    val positionMs: Long = 0L,
    val bufferedPositionMs: Long = 0L,
    val durationMs: Long = 0L,
    val isSeekPending: Boolean = false,
    val isCurrentItemSeekable: Boolean = true,
    val queueTrackIds: List<String> = emptyList(),
    val queueTrackMetas: List<QueueTrackMeta> = emptyList(),
    val shuffleOrder: List<Int> = emptyList(),
    val currentIndex: Int = 0,
    val isPendingDiscovery: Boolean = false,
    /** It came with a seasonal mix and is not in the library yet. */
    val isSeasonal: Boolean = false,
    val isStarred: Boolean = false,
    val userRating: Int = 0,
    val isOfflineCached: Boolean = false,
    val sourceLabel: String? = null,
    val offlineOnly: Boolean = false,
    val librarySecondaryAction: LibrarySecondaryAction = LibrarySecondaryAction.START_RADIO,
    val qualityProfileKey: String = OfflineSyncWorker.PROFILE_AUTO,
    val isUnmeteredNetwork: Boolean = true,
    val audioQualityProfile: FfiAudioQualityProfile = FfiAudioQualityProfile.LosslessFlac,
    val sleepTimer: SleepTimerState = SleepTimerState(),
    val replayGainMode: ReplayGainMode = ReplayGainMode.TRACK,
    val replayGainPreampDb: Float = 0.0f,
    val endlessEnabled: Boolean = true,
    val endlessFeel: String = ENDLESS_FEEL_BALANCED,
    val endlessLoading: Boolean = false,
    val endlessSync: FfiEndlessSync = FfiEndlessSync.LOADING,
    /** The last change could not be kept, and the values are those from before it. */
    val endlessNotSaved: Boolean = false,
    val endlessBatchSize: Int = DEFAULT_ENDLESS_BATCH_SIZE,
    val endlessTriggerRemaining: Int = DEFAULT_ENDLESS_TRIGGER_REMAINING,
    val endlessIncludeDiscovery: Boolean = false,
    val isRemoteControlling: Boolean = false,
    val castAvailable: Boolean = false,
    val castName: String? = null,
    val castVolume: Float = 0f,
    val castMuted: Boolean = false,
    /** A queue comes back when no New pick is left to play. */
    val queueWaits: Boolean = false,
    /** Nobody put a song between the New picks that play. */
    val hasOnlyPicks: Boolean = false,
    val notice: PlaybackNotice? = null,
    val activePlay: FfiActiveDiscoveryPlay? = null,
    val pausedBySystem: Boolean = false,
) {
    /** A press on the pick that plays brings the queue back. A song put in since would be lost, so then it pauses. */
    val pressEndsPreview: Boolean
        get() = queueWaits && hasOnlyPicks

    val previewCanCount: Boolean
        get() = activePlay?.isPreview == true && activePlay.generation != null &&
            (durationMs <= 0L || durationMs >= ScrobbleTracker.MIN_SCROBBLE_DURATION_MS)

    fun toTrackActionContext(): TrackActionContext? {
        val id = currentTrackId?.takeIf { it.isNotBlank() } ?: return null
        return TrackActionContext(
            trackId = id,
            isPendingDiscovery = isPendingDiscovery,
            isStarred = isStarred,
            userRating = userRating,
            isSeasonal = isSeasonal,
        )
    }
}

/** What a preview of a song outside the library does to the music of this phone. */
enum class ClipOverMusic {
    NONE,
    /** It sounds, and the music was silent before. */
    SOUNDS,
    /** The music waits for its end. */
    HOLDS,
}

/**
 * Shared state holder injected into both [SoulbeetMediaLibraryService] and the Compose `:app`
 * so Android phone UI and Android Auto observe and mutate one unified playback session.
 */
class SoulbeetMediaRepository {

    private val _playbackState = MutableStateFlow(MediaPlaybackUiState())
    val playbackState: StateFlow<MediaPlaybackUiState> = _playbackState.asStateFlow()

    private val _pendingDropTrackIds = MutableStateFlow<Set<String>>(emptySet())
    val pendingDropTrackIds: StateFlow<Set<String>> = _pendingDropTrackIds.asStateFlow()

    /** Songs that left for good since New picks started. The queue behind them returns without them. */
    private val _goneSongIds = MutableStateFlow<Set<String>>(emptySet())
    val goneSongIds: StateFlow<Set<String>> = _goneSongIds.asStateFlow()

    private val comingQueues = MutableStateFlow(0)

    /** Another queue was chosen and its songs are still being looked up. */
    val isQueueComing: Flow<Boolean> = comingQueues.map { it > 0 }.distinctUntilChanged()
    val queueComing: Boolean get() = comingQueues.value > 0

    /** A shared phone stops offering its controls while a car is using its player. */
    internal val carConnected = MutableStateFlow(false)
    val inCar = carConnected.asStateFlow()

    /** Told by the screen that has the preview. */
    val clip = MutableStateFlow(ClipOverMusic.NONE)

    private val _queueCuts = MutableStateFlow<Set<String>>(emptySet())

    /** Keys of what was taken out of the queue and can still return to it. */
    val queueCuts: StateFlow<Set<String>> = _queueCuts.asStateFlow()

    /** Another device that this phone controls. The notification shows it in place of the player here. */
    val elsewhere = MutableStateFlow<ElsewherePlayback?>(null)

    /** Told when somebody chooses what plays in the car, on a headset, the notification or the widget. */
    @Volatile
    var onMusicChosen: (() -> Unit)? = null

    private val _mixesSyncVersion = MutableStateFlow(0L)
    val mixesSyncVersion: StateFlow<Long> = _mixesSyncVersion.asStateFlow()

    // Only an open app can show it, so a late reader gets nothing.
    private var _skippedToSaved = MutableSharedFlow<SkippedSong>(extraBufferCapacity = 1)
    /** A song that was left for a saved one. */
    val skippedToSaved: SharedFlow<SkippedSong> get() = _skippedToSaved.asSharedFlow()

    private val _localeVersion = MutableStateFlow(0L)
    val localeVersion: StateFlow<Long> = _localeVersion.asStateFlow()

    private val _streamBaseOffsetMs = MutableStateFlow(0L)
    val streamBaseOffsetMs: StateFlow<Long> = _streamBaseOffsetMs.asStateFlow()
    // After an idle seek to zero Media3 keeps the old segment length until it prepares again.
    @Volatile internal var awaitingFullStream = false
    @Volatile var sequentialTrackId: String? = null
        internal set
    /** Nothing of the current song is loaded any more. A new place waits for the next start. */
    @Volatile var sourceLost = false
        internal set

    fun setStreamBaseOffsetMs(offsetMs: Long) {
        _streamBaseOffsetMs.value = offsetMs.coerceAtLeast(0L)
    }

    // Media3 can start extracting an upcoming track before it becomes the current one.
    internal fun streamDurationMs(trackId: String): Long {
        val state = playbackState.value
        if (state.currentTrackId == trackId && state.durationMs > 0L) return state.durationMs
        return state.queueTrackMetas.firstOrNull { it.trackId == trackId }?.durationMs ?: 0L
    }

    // After a timeOffset request Media3 measures only the remaining audio.
    fun effectiveDurationMs(playerDurationMs: Long?): Long {
        val known = playbackState.value.durationMs
        val offset = streamBaseOffsetMs.value
        if ((offset > 0L || awaitingFullStream) && known > 0L) return known
        val measured = playerDurationMs?.takeIf { it > 0L } ?: return known
        return offset + measured
    }

    fun notifyMixesSynced() {
        _mixesSyncVersion.update { it + 1L }
    }

    fun notifyLocaleChanged() {
        _localeVersion.update { it + 1L }
    }

    fun setPendingDropTrackIds(ids: Set<String>) {
        val clean = ids.asSequence()
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .toSet()
        _pendingDropTrackIds.value = clean
    }

    internal fun updateQueueCuts(keys: Set<String>) {
        _queueCuts.value = keys
    }

    fun addPendingDropTrackId(trackId: String) {
        val clean = trackId.trim()
        if (clean.isEmpty()) return
        _pendingDropTrackIds.update { it + clean }
    }

    fun removePendingDropTrackId(trackId: String) {
        val clean = trackId.trim()
        if (clean.isEmpty()) return
        _pendingDropTrackIds.update { it - clean }
    }

    /** The song was dropped and Undo is over, or it was deleted. One that is only hidden stays. */
    fun songIsGone(trackId: String) {
        val clean = trackId.trim()
        if (clean.isNotEmpty()) _goneSongIds.update { it + clean }
    }

    /** The server did not take it. */
    fun songIsBack(trackId: String) = _goneSongIds.update { it - trackId.trim() }

    internal fun forgetGoneSongs() {
        _goneSongIds.value = emptySet()
    }

    internal fun updateQueueWaits(waits: Boolean) {
        _playbackState.update { it.copy(queueWaits = waits) }
    }

    /** What is looked up here is newer than a queue that waits, so that one does not come back meanwhile. */
    suspend fun <T> whileQueueComes(lookUp: suspend () -> T): T {
        comingQueues.update { it + 1 }
        try {
            return lookUp()
        } finally {
            comingQueues.update { it - 1 }
        }
    }

    internal var transferClock: ((String, Boolean) -> FfiActiveDiscoveryPlay?)? = null

    fun freezeTransfer(playId: String, frozen: Boolean): FfiActiveDiscoveryPlay? =
        transferClock?.invoke(playId, frozen)

    fun onDiscoveryHistoryChanged(policy: FfiDiscoveryHistory?) {
        _playbackState.update { state ->
            val play = state.activePlay ?: return@update state
            if (play.generation == null || play.submitted) return@update state
            if (policy != null && policy.enabled && policy.generation == play.generation &&
                policy.userId == play.expectedUserId && policy.server == play.expectedServer
            ) state else state.copy(activePlay = play.copy(generation = null))
        }
    }

    internal fun updatePlay(active: FfiActiveDiscoveryPlay?) {
        _playbackState.update { it.copy(activePlay = active) }
    }

    fun updateActiveTrack(
        trackId: String?,
        title: String,
        artist: String,
        album: String,
        coverArtId: String?,
        durationMs: Long,
        queueTrackIds: List<String>,
        currentIndex: Int,
        isPendingDiscovery: Boolean,
        isStarred: Boolean,
        userRating: Int,
        isOfflineCached: Boolean,
        sourceLabel: String?,
        queueTrackMetas: List<QueueTrackMeta> = emptyList(),
        shuffleOrder: List<Int> = emptyList(),
        activePlay: FfiActiveDiscoveryPlay? = null,
        isSeasonal: Boolean = false,
    ) {
        _playbackState.update { prev ->
            val sameTrack = prev.currentTrackId == trackId
            prev.copy(
                currentTrackId = trackId,
                activePlay = activePlay,
                title = title,
                artist = artist,
                album = album,
                coverArtId = coverArtId,
                durationMs = durationMs.coerceAtLeast(0L),
                positionMs = if (sameTrack) prev.positionMs else 0L,
                bufferedPositionMs = if (sameTrack) prev.bufferedPositionMs else 0L,
                isSeekPending = if (sameTrack) prev.isSeekPending else false,
                isCurrentItemSeekable = if (sameTrack) prev.isCurrentItemSeekable else true,
                queueTrackIds = queueTrackIds,
                queueTrackMetas = queueTrackMetas,
                shuffleOrder = shuffleOrder,
                currentIndex = currentIndex.coerceAtLeast(0),
                isPendingDiscovery = isPendingDiscovery,
                isSeasonal = isSeasonal,
                isStarred = isStarred,
                userRating = userRating,
                isOfflineCached = isOfflineCached,
                sourceLabel = sourceLabel ?: prev.sourceLabel,
                notice = null,
            )
        }
    }

    /**
     * A system pause (e.g. headphones unplugged) holds member controls until music starts again.
     * Only the service and audio route receiver know why playback stopped.
     */
    fun observePlayWhenReady(playWhenReady: Boolean, reason: Int) {
        val intentional = reason == Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST ||
            reason == Player.PLAY_WHEN_READY_CHANGE_REASON_REMOTE
        if (!playWhenReady && intentional) return
        _playbackState.update { it.copy(pausedBySystem = !playWhenReady) }
    }

    fun updatePlaybackStatus(
        isPlaying: Boolean,
        isBuffering: Boolean,
        positionMs: Long,
        durationMs: Long,
        bufferedPositionMs: Long? = null,
        isSeekPending: Boolean? = null,
        isCurrentItemSeekable: Boolean? = null,
        playWhenReady: Boolean? = null,
        activePlay: FfiActiveDiscoveryPlay? = null,
    ) {
        _playbackState.update { prev ->
            prev.copy(
                isPlaying = isPlaying,
                playWhenReady = playWhenReady ?: prev.playWhenReady,
                activePlay = activePlay ?: prev.activePlay,
                isBuffering = isBuffering,
                positionMs = positionMs.coerceAtLeast(0L),
                bufferedPositionMs = bufferedPositionMs?.coerceAtLeast(0L) ?: prev.bufferedPositionMs,
                durationMs = if (durationMs > 0L) durationMs else prev.durationMs,
                isSeekPending = isSeekPending ?: prev.isSeekPending,
                isCurrentItemSeekable = isCurrentItemSeekable ?: prev.isCurrentItemSeekable,
            )
        }
    }

    fun updateIsOfflineCached(trackId: String, isOfflineCached: Boolean) {
        val clean = trackId.trim()
        if (clean.isEmpty()) return
        _playbackState.update { prev ->
            if (prev.currentTrackId != clean || prev.isOfflineCached == isOfflineCached) {
                prev
            } else {
                prev.copy(isOfflineCached = isOfflineCached)
            }
        }
    }

    fun updateTrackContext(context: TrackActionContext) {
        _playbackState.update { prev ->
            if (prev.currentTrackId != context.trackId) {
                prev
            } else {
                prev.copy(
                    isPendingDiscovery = context.isPendingDiscovery,
                    isSeasonal = context.isSeasonal,
                    isStarred = context.isStarred,
                    userRating = context.userRating,
                )
            }
        }
    }

    fun updateQueue(
        queueTrackIds: List<String>,
        currentIndex: Int,
        queueTrackMetas: List<QueueTrackMeta> = emptyList(),
        shuffleOrder: List<Int> = emptyList(),
        hasOnlyPicks: Boolean = false,
    ) {
        _playbackState.update { prev ->
            prev.copy(
                hasOnlyPicks = hasOnlyPicks,
                queueTrackIds = queueTrackIds,
                queueTrackMetas = queueTrackMetas,
                shuffleOrder = shuffleOrder,
                currentIndex = currentIndex.coerceAtLeast(0),
            )
        }
    }

    private val endlessMutex = Mutex()
    private val endlessGeneration = AtomicLong()

    private fun MediaPlaybackUiState.endlessSettings() = FfiEndlessSettings(
        enabled = endlessEnabled,
        feel = parseEndlessFeel(endlessFeel),
        batchSize = endlessBatchSize.toUInt(),
        triggerRemaining = endlessTriggerRemaining.toUInt(),
        includeDiscovery = endlessIncludeDiscovery,
    )

    private fun applyEndless(settings: FfiEndlessSettings, sync: FfiEndlessSync) {
        _playbackState.update {
            it.copy(
                endlessEnabled = settings.enabled,
                endlessFeel = endlessFeelToKey(settings.feel),
                endlessBatchSize = settings.batchSize.toInt(),
                endlessTriggerRemaining = settings.triggerRemaining.toInt(),
                endlessIncludeDiscovery = settings.includeDiscovery,
                endlessSync = sync,
            )
        }
    }

    // Phone and car share a single ordered stream of edits. Only the newest response
    // can refresh the active session, even when a read completes during a gesture.
    suspend fun syncEndlessSettings(
        core: CoreClient,
        isCurrent: () -> Boolean,
        replay: Boolean = false,
        useLocal: Boolean? = null,
        edit: ((FfiEndlessSettings) -> FfiEndlessSettings)? = null,
    ): FfiEndlessSettings? {
        if (!isCurrent()) return null
        val before = playbackState.value.endlessSettings()
        val after = edit?.invoke(before)
        if (after == before) return null
        val generation = endlessGeneration.incrementAndGet()
        if (after != null) applyEndless(after, playbackState.value.endlessSync)
        // Only what the listener does takes the words about an unsaved change back.
        if (after != null || replay || useLocal != null) _playbackState.update { it.copy(endlessNotSaved = false) }
        return endlessMutex.withLock {
            if (!isCurrent()) return@withLock null
            val result = try {
                core.syncEndlessSettings(before, after, replay, useLocal)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                if (generation == endlessGeneration.get() && isCurrent()) {
                    if (after != null) {
                        applyEndless(before, playbackState.value.endlessSync)
                        _playbackState.update { it.copy(endlessNotSaved = true) }
                    } else {
                        _playbackState.update { it.copy(endlessSync = FfiEndlessSync.UNAVAILABLE) }
                    }
                }
                return@withLock null
            }
            if (generation != endlessGeneration.get() || !isCurrent()) return@withLock null
            if (result.sync == FfiEndlessSync.UNAVAILABLE) {
                _playbackState.update { it.copy(endlessSync = result.sync) }
                return@withLock null
            }
            applyEndless(result.settings, result.sync)
            result.settings.takeIf { it != before || after != null }
        }
    }

    fun clearEndlessSettings() {
        endlessGeneration.incrementAndGet()
        applyEndless(MediaPlaybackUiState().endlessSettings(), FfiEndlessSync.LOADING)
        _playbackState.update { it.copy(endlessNotSaved = false) }
    }

    fun updateEndlessSettings(
        enabled: Boolean,
        feel: String,
        batchSize: Int,
        triggerRemaining: Int,
        includeDiscovery: Boolean,
    ) {
        _playbackState.update { prev ->
            prev.copy(
                endlessEnabled = enabled,
                endlessFeel = normalizeEndlessFeelKey(feel),
                endlessBatchSize = batchSize.coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE),
                endlessTriggerRemaining = triggerRemaining.coerceIn(
                    MIN_ENDLESS_TRIGGER_REMAINING,
                    MAX_ENDLESS_TRIGGER_REMAINING,
                ),
                endlessIncludeDiscovery = includeDiscovery,
            )
        }
    }

    fun updateEndlessEnabled(enabled: Boolean) {
        _playbackState.update { it.copy(endlessEnabled = enabled) }
    }

    fun updateEndlessFeel(feel: String) {
        _playbackState.update { it.copy(endlessFeel = normalizeEndlessFeelKey(feel)) }
    }

    fun updateEndlessLoading(loading: Boolean) {
        _playbackState.update { it.copy(endlessLoading = loading) }
    }

    internal var cast: GoogleCast? = null

    fun prepareCast(context: android.content.Context) { cast?.prepare(context) }
    fun openCast(context: android.content.Context) { cast?.open(context) }

    fun castVolume(level: Float) { cast?.volume(level) }
    fun castMute(muted: Boolean) { cast?.mute(muted) }

    internal fun updateCast(available: Boolean, name: String? = null, volume: Float = 0f, muted: Boolean = false) {
        _playbackState.update {
            it.copy(castAvailable = available, castName = name, castVolume = volume, castMuted = muted)
        }
    }

    fun setRemoteControlling(remoteControlling: Boolean) {
        _playbackState.update {
            it.copy(
                isRemoteControlling = remoteControlling,
                notice = it.notice.takeUnless { remoteControlling },
            )
        }
    }

    fun setLibrarySecondaryAction(action: LibrarySecondaryAction) {
        _playbackState.update { it.copy(librarySecondaryAction = action) }
    }

    fun setAudioQualityProfile(profile: FfiAudioQualityProfile) {
        _playbackState.update { it.copy(audioQualityProfile = profile) }
    }

    fun setQualityProfileKey(profileKey: String) {
        _playbackState.update { prev ->
            prev.copy(
                qualityProfileKey = profileKey,
                audioQualityProfile = resolveEffectiveAudioQuality(profileKey, prev.isUnmeteredNetwork),
            )
        }
    }

    fun setIsUnmeteredNetwork(isUnmetered: Boolean) {
        _playbackState.update { prev ->
            prev.copy(
                isUnmeteredNetwork = isUnmetered,
                audioQualityProfile = resolveEffectiveAudioQuality(prev.qualityProfileKey, isUnmetered),
            )
        }
    }

    fun updateSleepTimer(sleepTimer: SleepTimerState) {
        _playbackState.update { it.copy(sleepTimer = sleepTimer) }
    }

    fun setReplayGainMode(mode: ReplayGainMode) {
        _playbackState.update { it.copy(replayGainMode = mode) }
    }

    fun setReplayGainPreampDb(preampDb: Float) {
        val sanitized = ReplayGainCalculator.sanitizePreampDb(preampDb)
        _playbackState.update { it.copy(replayGainPreampDb = sanitized) }
    }

    fun setOfflineOnly(offlineOnly: Boolean) {
        _playbackState.update { it.copy(offlineOnly = offlineOnly) }
        if (!offlineOnly) forgetFailure(PlaybackFailure.OFFLINE_ONLY)
    }

    /** [cause] stopped being true, so the song waits for Play like any other. */
    fun forgetFailure(cause: PlaybackFailure) {
        _playbackState.update { if (it.notice == PlaybackNotice.Failed(cause)) it.copy(notice = null) else it }
    }

    fun reportSkippedToSaved(song: SkippedSong) {
        _skippedToSaved.tryEmit(song)
    }

    /** While another device plays, a failure from here is not shown. */
    fun setNotice(notice: PlaybackNotice?) {
        _playbackState.update { if (it.isRemoteControlling) it else it.copy(notice = notice) }
    }

    /**
     * Clears active track and playback state (e.g. when the player transitions to `null` or stops)
     * while preserving user preferences (`offlineOnly`, `librarySecondaryAction`, `audioQualityProfile`).
     */
    fun clearActiveTrack() {
        sequentialTrackId = null
        awaitingFullStream = false
        _streamBaseOffsetMs.value = 0L
        _playbackState.update { prev ->
            prev.copy(
                currentTrackId = null,
                activePlay = null,
                title = "",
                artist = "",
                album = "",
                coverArtId = null,
                isPlaying = false,
                playWhenReady = false,
                isBuffering = false,
                positionMs = 0L,
                bufferedPositionMs = 0L,
                durationMs = 0L,
                isSeekPending = false,
                isCurrentItemSeekable = true,
                queueTrackIds = emptyList(),
                queueTrackMetas = emptyList(),
                shuffleOrder = emptyList(),
                currentIndex = 0,
                isPendingDiscovery = false,
                isSeasonal = false,
                isStarred = false,
                userRating = 0,
                isOfflineCached = false,
                sourceLabel = null,
                endlessLoading = false,
                notice = null,
            )
        }
    }

    fun reset() {
        // A listener left from before that never runs again would hold the only place for good.
        _skippedToSaved = MutableSharedFlow(extraBufferCapacity = 1)
        endlessGeneration.incrementAndGet()
        sequentialTrackId = null
        sourceLost = false
        awaitingFullStream = false
        _streamBaseOffsetMs.value = 0L
        _playbackState.value = MediaPlaybackUiState()
        _pendingDropTrackIds.value = emptySet()
        _goneSongIds.value = emptySet()
        _queueCuts.value = emptySet()
        clip.value = ClipOverMusic.NONE
    }

    companion object {
        /**
         * Process-wide default repository shared between [SoulbeetMediaLibraryService] and the
         * upcoming Jetpack Compose `:app` module.
         */
        val shared: SoulbeetMediaRepository = SoulbeetMediaRepository()
    }
}
