package org.soulbeet.media

import android.os.Handler
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlaybackException
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionError
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import java.util.concurrent.Executor

/** Owned by the player thread. A pause, stop, focus loss or new selection supersedes pending work. */
@OptIn(UnstableApi::class)
internal class TransportIntent {
    // Only the player thread advances this value. The outbox checks it just before writing.
    @Volatile
    var generation: Long = 0
        private set

    // A natural transition retires work tied to the previous occurrence (including
    // seed radio and retries), but the listener's pending queue choice still stands.
    private var selectionGeneration = 0L

    // Only explicit queue replacements or clears retire pending additive/reorder queue edits.
    // Natural auto-advance, pause, focus loss, or seeding an empty queue must not drop them.
    @Volatile
    var queueReplacementGeneration: Long = 0
        private set

    fun advance(transitionReason: Int? = null, queueReplaced: Boolean = false): Long {
        generation++
        if (transitionReason != Player.MEDIA_ITEM_TRANSITION_REASON_AUTO &&
            transitionReason != Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT
        ) selectionGeneration = generation
        if (queueReplaced) queueReplacementGeneration++
        return generation
    }

    fun isCurrent(request: Long): Boolean = request == generation

    fun isQueueCurrent(queueGeneration: Long): Boolean = queueGeneration == queueReplacementGeneration

    fun canResume(request: Long, player: Player): Boolean =
        isCurrent(request) && player.playWhenReady &&
            player.playbackSuppressionReason == Player.PLAYBACK_SUPPRESSION_REASON_NONE

    suspend fun retry(request: Long, player: Player, backoffMs: Long, activePlayer: () -> Player?) {
        val mediaId = player.currentMediaItem?.mediaId ?: return
        delay(backoffMs)
        if (activePlayer() !== player || !canResume(request, player)) return
        if (player.currentMediaItem?.mediaId != mediaId) return
        // prepare() retains playWhenReady. Never issue play() from a delayed retry.
        player.prepare()
    }

    fun canCommitRadio(request: Long, player: Player, seedTrackId: String): Boolean {
        if (!isCurrent(request) || player.currentMediaItemIndex !in 0 until player.mediaItemCount) return false
        val seed = player.currentMediaItem ?: return false
        return AutoBrowseTree.resolveTrackId(seed) == seedTrackId
    }

    /**
     * A successful empty result instructs Media3 to clear the queue. Only a deliberate clear may
     * return one. Rejections need a controller state refresh even when they were silently
     * superseded by a newer request (null error).
     */
    suspend fun resolveSelection(
        request: Long,
        clear: Boolean,
        onRejected: (SessionError?) -> Unit,
        resolve: suspend () -> HydratedQueueResult?,
    ): HydratedQueueResult {
        fun requireCurrent() {
            if (request != selectionGeneration) {
                onRejected(null)
                throw UnsupportedOperationException("Selection superseded")
            }
        }
        requireCurrent()
        if (clear) return HydratedQueueResult(emptyList(), C.INDEX_UNSET, C.TIME_UNSET)
        val result = try {
            resolve()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            requireCurrent()
            val error = SessionError(SessionError.ERROR_IO, "I couldn’t reach your library. Try again in a moment.")
            onRejected(error)
            throw UnsupportedOperationException(error.message, e)
        }
        requireCurrent()
        if (result != null && result.items.isNotEmpty()) return result
        val error = if (result == null) {
            AutoLibraryState.unavailable()
        } else {
            SessionError(SessionError.ERROR_BAD_VALUE, "I couldn’t find that song.")
        }
        onRejected(error)
        throw UnsupportedOperationException(error.message)
    }
}

/** An error leaves ExoPlayer idle until something prepares it again. Only asks the player itself. */
internal val Player.lostSource: Boolean
    get() = playbackState == Player.STATE_IDLE && playerError != null

/** Whether [error] ended another song than the current one. It can be on its way while the listener leaves that song. */
@OptIn(UnstableApi::class)
internal fun Player.hasLeftSongOf(error: PlaybackException): Boolean {
    val song = (error as? ExoPlaybackException)?.mediaPeriodId?.periodUid ?: return false
    val timeline = currentTimeline
    val period = timeline.getIndexOfPeriod(song)
    return period == C.INDEX_UNSET ||
        timeline.getPeriod(period, Timeline.Period()).windowIndex != currentMediaItemIndex
}

/**
 * Media3 executes a modern controller's set, prepare and play as separate commands in
 * one interaction. A failed set leaves the old queue installed. Ignore its trailing
 * playback commands only until that controller's interaction finishes.
 */
@OptIn(UnstableApi::class)
internal class SessionTransportPlayer(
    player: Player,
    private val currentController: () -> MediaSession.ControllerInfo?,
    private val onIdlePause: () -> Unit,
    private val onQueueCleared: () -> Unit = {},
    private val onIdleSeek: (Long) -> Boolean = { false },
    /** Whether a queue follows the last song, and what shows it. The latter is false when nothing came. */
    private val queueFollows: () -> Boolean = { false },
    private val onNextAfterLast: () -> Boolean = { false },
) : ForwardingPlayer(player) {
    private val rejected = mutableSetOf<MediaSession.ControllerInfo>()
    private var handlingFailedResumption = false
    private val listeners = mutableSetOf<Player.Listener>()
    private var notice: String? = null
    private var failure: PlaybackException? = null
    private var stopped = false
    private var silent = false
    private var takingOver = false

    /** What a press outside the app has done. A notice goes before it. */
    val said = PassingWords(::publishNotice)

    init {
        player.addListener(object : Player.Listener {
            override fun onPlaybackStateChanged(playbackState: Int) {
                if (playbackState != Player.STATE_IDLE) silent = false
            }
        })
    }

    /** Nothing of the song is loaded, because it failed or gave no sound. */
    val lostSource: Boolean
        get() = wrappedPlayer.lostSource || silent && wrappedPlayer.playbackState == Player.STATE_IDLE

    /** Ends a song that loads but gives no sound. ExoPlayer sees no error there. */
    fun stopSilent() {
        silent = true
        super.stop()
    }

    /**
     * Puts [text] in the artist's place in the notification, on the lock screen and in the car.
     * [failed] when only the listener can go on.
     */
    fun showNotice(text: String?, failed: Boolean) {
        notice = text
        failure = text?.takeIf { failed }
            ?.let { PlaybackException(it, null, PlaybackException.ERROR_CODE_UNSPECIFIED) }
        publishNotice()
    }

    /** ExoPlayer reports its own state and error first. Correct them before a controller reads them. */
    fun publishNotice() {
        for (listener in listeners.toList()) {
            listener.onPlaybackStateChanged(playbackState)
            listener.onMediaMetadataChanged(mediaMetadata)
        }
    }

    /** ExoPlayer offers Next only in front of another song. */
    override fun getAvailableCommands(): Player.Commands {
        val commands = super.getAvailableCommands()
        if (!queueFollows()) return commands
        return commands.buildUpon()
            .addAll(Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
            .build()
    }

    override fun isCommandAvailable(command: Int): Boolean = availableCommands.contains(command)

    fun publishCommands() {
        for (listener in listeners.toList()) listener.onAvailableCommandsChanged(availableCommands)
    }

    override fun addListener(listener: Player.Listener) {
        super.addListener(listener)
        listeners += listener
    }

    override fun removeListener(listener: Player.Listener) {
        super.removeListener(listener)
        listeners -= listener
    }

    // An idle session loses its notification, and with it the way to try again.
    override fun getPlaybackState(): Int = when {
        !lostSource || stopped -> super.getPlaybackState()
        playWhenReady -> Player.STATE_BUFFERING
        else -> Player.STATE_READY
    }

    // The original message can name the server.
    override fun getPlayerError(): PlaybackException? = failure

    override fun getMediaMetadata(): MediaMetadata {
        val metadata = super.getMediaMetadata()
        val text = notice ?: said.text ?: return metadata
        return metadata.buildUpon()
            .setArtist(text)
            .setSubtitle(text.takeIf { metadata.subtitle != null })
            .build()
    }

    private fun reopenLostSource() {
        stopped = false
        if (lostSource) super.prepare()
    }

    /** Another song starts right away when the listener leaves one that did not load. */
    private inline fun leavingLostSource(seek: () -> Unit) {
        val lost = lostSource
        val failed = failure != null
        val from = currentMediaItemIndex
        seek()
        if (!lost || currentMediaItemIndex == from) return
        reopenLostSource()
        if (failed) super.play()
    }

    fun rejectSelection(controller: MediaSession.ControllerInfo) {
        // Legacy playFrom* calls play only on success, and has no interaction-finished
        // callback on failure. Its next command is always a separate user action.
        if (controller.controllerVersion != MediaSession.ControllerInfo.LEGACY_CONTROLLER_VERSION) {
            rejected.add(controller)
        }
    }

    fun finishInteraction(controller: MediaSession.ControllerInfo) {
        rejected.remove(controller)
    }

    fun isRejected(controller: MediaSession.ControllerInfo): Boolean = controller in rejected

    /** The speaker is gone. A Play that is still on its way to it does not start this phone. */
    fun takeOver() {
        takingOver = true
        Handler(applicationLooper).post { takingOver = false }
    }

    private fun blocked() =
        takingOver || handlingFailedResumption || currentController()?.let(::isRejected) == true

    override fun prepare() {
        if (blocked()) return
        stopped = false
        super.prepare()
    }

    override fun stop() {
        stopped = true
        super.stop()
    }

    override fun seekTo(positionMs: Long) {
        if (wrappedPlayer.playbackState == Player.STATE_IDLE && onIdleSeek(positionMs)) return
        super.seekTo(positionMs)
    }

    override fun seekTo(mediaItemIndex: Int, positionMs: Long) {
        val idle = wrappedPlayer.playbackState == Player.STATE_IDLE
        if (idle && mediaItemIndex == currentMediaItemIndex && onIdleSeek(positionMs)) return
        leavingLostSource { super.seekTo(mediaItemIndex, positionMs) }
    }

    override fun seekToDefaultPosition(mediaItemIndex: Int) {
        leavingLostSource { super.seekToDefaultPosition(mediaItemIndex) }
    }

    override fun seekToNext() {
        if (!onNextAfterLast()) leavingLostSource { super.seekToNext() }
    }

    override fun seekToNextMediaItem() {
        if (!onNextAfterLast()) leavingLostSource { super.seekToNextMediaItem() }
    }

    override fun seekToPrevious() = leavingLostSource { super.seekToPrevious() }

    override fun seekToPreviousMediaItem() = leavingLostSource { super.seekToPreviousMediaItem() }

    override fun seekToDefaultPosition() {
        if (!blocked()) super.seekToDefaultPosition()
    }

    override fun play() {
        if (blocked()) return
        reopenLostSource()
        super.play()
    }

    override fun pause() {
        if (blocked()) return
        // ExoPlayer emits no playWhenReady event for a pause while already paused.
        if (!playWhenReady) onIdlePause()
        super.pause()
    }

    override fun setPlayWhenReady(playWhenReady: Boolean) {
        if (blocked()) return
        if (!playWhenReady && !this.playWhenReady) onIdlePause()
        if (playWhenReady) reopenLostSource()
        super.setPlayWhenReady(playWhenReady)
    }

    override fun clearMediaItems() {
        onQueueCleared()
        super.clearMediaItems()
    }

    // Media3 1.5.1 calls handlePlayButtonAction even from onPlaybackResumption's
    // failure listener, without setting controllerForCurrentRequest. Scope the guard
    // to that callback, so a later Play can immediately resume the current queue.
    fun <T> guardResumption(result: ListenableFuture<T>): ListenableFuture<T> =
        object : ListenableFuture<T> by result {
            override fun addListener(listener: Runnable, executor: Executor) {
                result.addListener({
                    val previous = handlingFailedResumption
                    try {
                        handlingFailedResumption = runCatching { Futures.getDone(result) }.isFailure
                        listener.run()
                    } finally {
                        handlingFailedResumption = previous
                    }
                }, executor)
            }
        }
}
