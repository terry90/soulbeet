package org.soulbeet.media

import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.DeviceInfo
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.ForwardingSimpleBasePlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.ForwardingTimeline
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.yield
import org.soulbeet.corebindings.CoreClient
import java.util.UUID

interface CastLibrary {
    suspend fun castUrl(core: CoreClient, song: String, raw: Boolean): String
    /** False when playback changed before the request could start. */
    suspend fun announceCast(core: CoreClient, song: String, playId: String): Boolean
}

internal class CastSource(val url: String, val mime: String, val converted: Boolean)

internal interface Receiver {
    val volume: Float
    val muted: Boolean
    fun volume(level: Float)
    fun mute(muted: Boolean)
    fun load(id: String, source: CastSource, item: MediaItem, position: Long, play: Boolean)
    fun play(play: Boolean)
    fun seek(position: Long)
    fun stop()
}

internal enum class ReceiverState { PLAYING, PAUSED, WAITING, FINISHED, FAILED }

// ForwardingSimpleBasePlayer registers a listener in its constructor and normally owns its delegate.
@OptIn(UnstableApi::class)
private class CastQueue(local: Player) : ForwardingPlayer(local) {
    private val observers = mutableListOf<Player.Listener>()
    override fun addListener(listener: Player.Listener) {
        observers += listener
        super.addListener(listener)
    }
    override fun isLoading() = false
    fun detach() {
        for (listener in observers) super.removeListener(listener)
        observers.clear()
    }
}

/** Exo retains window identities and shuffle order while stopped. Only the current window leaves the phone. */
@OptIn(UnstableApi::class)
internal class OutputPlayer(
    private val local: ExoPlayer,
    private val scope: CoroutineScope,
    private val source: suspend (String, Boolean) -> CastSource,
    private val onFailure: () -> Unit,
    private val now: () -> Long = SystemClock::elapsedRealtime,
) : ForwardingSimpleBasePlayer(CastQueue(local)) {
    private var receiver: Receiver? = null
    private val casting get() = receiver != null
    private var ready = false
    private var wantsPlay = false
    private var phase = STATE_IDLE
    private var automatic = false
    private var anchor = 0L
    private var position = 0L
        set(value) {
            field = value
            anchor = SystemClock.elapsedRealtime()
        }
    private var loadJob: Job? = null
    private var timeout: Job? = null
    private var loadId: String? = null
    private var pendingSeek: Long? = null
    private var pendingPlay: Boolean? = null
    private var canConvert = false
    private var suspended = false
    private var loadedAt = 0L
    private var acknowledged = false
    /** The song was over on the speaker before its pause arrived. Play goes on with the next one. */
    private val ranOut get() = phase == STATE_READY && loadId == null

    init {
        player.addListener(object : Player.Listener {
            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
                if (casting) select(local.currentPosition)
            }
        })
    }

    fun connect(output: Receiver, absolutePosition: Long) {
        wantsPlay = playWhenReady && playbackState != STATE_ENDED
        receiver = output
        suspended = false
        select(absolutePosition)
        local.pause()
        local.stop()
        invalidateState()
    }

    fun disconnect() {
        if (!casting) return
        val resume = currentPosition.coerceAtLeast(0)
        cancelLoad()
        if (local.currentMediaItem != null) local.seekTo(resume)
        receiver = null
        invalidateState()
        (player as CastQueue).detach()
    }

    private fun cancelLoad() {
        loadJob?.cancel()
        timeout?.cancel()
        loadId = null
        pendingPlay = null
        pendingSeek = null
        acknowledged = false
        canConvert = false
        ready = false
    }

    private fun select(at: Long, convert: Boolean = false) {
        val output = receiver ?: return
        val item = local.currentMediaItem
        val replacing = loadId != null
        cancelLoad()
        position = at.coerceAtLeast(0)
        phase = if (item == null) STATE_IDLE else STATE_BUFFERING
        if (replacing) output.stop()
        if (item == null || suspended) return
        loadJob = scope.launch {
            // Coalesce a synchronous queue replacement, prepare, seek and play.
            yield()
            val song = AutoBrowseTree.resolveTrackId(item)
            try {
                check(item.mediaMetadata.extras?.getBoolean(AutoBrowseTree.EXTRA_OFFLINE_ONLY) != true && song.isNotBlank())
                val media = source(song, convert)
                coroutineContext.ensureActive()
                if (receiver !== output || suspended) return@launch
                val id = UUID.randomUUID().toString()
                loadId = id
                canConvert = !media.converted
                loadedAt = now()
                pendingPlay = wantsPlay
                waitForReceiver()
                output.load(id, media, item, position, wantsPlay)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                coroutineContext.ensureActive()
                onFailure()
            }
        }
    }

    private fun waitForReceiver() {
        timeout?.cancel()
        timeout = scope.launch {
            delay(30_000)
            onFailure()
        }
    }

    fun suspendOutput() {
        if (!casting) return
        position = currentPosition
        suspended = true
        acknowledged = false
        timeout?.cancel()
        loadJob?.cancel()
        if (phase == STATE_READY && !ranOut) phase = STATE_BUFFERING
        invalidateState()
    }

    fun resumeOutput() {
        if (!suspended || !casting) return
        suspended = false
        if (phase == STATE_BUFFERING) {
            if (loadId == null) select(position) else waitForReceiver()
        }
        invalidateState()
    }

    fun received(id: String, status: ReceiverState, at: Long) {
        val output = receiver ?: return
        if (suspended || id != loadId) return
        when (status) {
            ReceiverState.FAILED -> {
                if (!canConvert || ready) return onFailure()
                select(position, convert = true)
            }
            ReceiverState.FINISHED -> {
                if (!ready) return
                position = duration.takeIf { it > 0 } ?: at
                if (wantsPlay) {
                    goNext()
                } else {
                    cancelLoad()
                    phase = STATE_READY
                }
            }
            ReceiverState.WAITING -> {
                if (ready && pendingSeek == null) position = at.coerceAtLeast(0)
                phase = STATE_BUFFERING
                if (timeout?.isActive != true) waitForReceiver()
            }
            ReceiverState.PLAYING, ReceiverState.PAUSED -> {
                val playing = status == ReceiverState.PLAYING
                val first = !acknowledged
                acknowledged = true
                if (first) {
                    pendingSeek?.let(output::seek)
                    if (pendingPlay != null && pendingPlay != playing) output.play(wantsPlay)
                }
                if (pendingPlay != null && pendingPlay != playing) return
                if (pendingSeek?.let { kotlin.math.abs(it - at) > 2_000 } == true) return
                pendingSeek = null
                pendingPlay = null
                timeout?.cancel()
                position = at.coerceAtLeast(0)
                wantsPlay = playing
                ready = true
                phase = STATE_READY
            }
        }
        invalidateState()
    }

    private fun goNext() {
        val next = currentTimeline.getNextWindowIndex(currentMediaItemIndex, repeatMode, shuffleModeEnabled)
        cancelLoad()
        if (next == C.INDEX_UNSET) {
            phase = STATE_ENDED
        } else {
            automatic = true
            if (next == currentMediaItemIndex) select(0) else local.seekTo(next, 0)
        }
    }

    fun volumeChanged() = invalidateState()

    override fun getState(): State {
        val base = super.getState()
        val remote = receiver ?: return base
        val commands = base.availableCommands.buildUpon()
            .addAll(COMMAND_GET_DEVICE_VOLUME, COMMAND_SET_DEVICE_VOLUME_WITH_FLAGS, COMMAND_ADJUST_DEVICE_VOLUME_WITH_FLAGS)
        if (!base.timeline.isEmpty) commands.addAll(COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM, COMMAND_SEEK_BACK, COMMAND_SEEK_FORWARD)
        val state = base.buildUpon()
            .setAvailableCommands(commands.build())
            .setPlaylist(CastTimeline(base.timeline), base.currentTracks, base.currentMetadata)
            .setDeviceInfo(DeviceInfo.Builder(DeviceInfo.PLAYBACK_TYPE_REMOTE).setMaxVolume(100).build())
            .setDeviceVolume((remote.volume * 100).toInt().coerceIn(0, 100))
            .setIsDeviceMuted(remote.muted)
            .setPlayerError(null)
            .setIsLoading(false)
            .setPlaybackSuppressionReason(PLAYBACK_SUPPRESSION_REASON_NONE)
            .setPlayWhenReady(wantsPlay, PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackState(if (base.timeline.isEmpty) STATE_IDLE else phase)
            .setContentPositionMs(
                if (wantsPlay && phase == STATE_READY) position + SystemClock.elapsedRealtime() - anchor else position,
            )
            .setContentBufferedPositionMs { position }
            .setTotalBufferedDurationMs { 0 }
        if (automatic) {
            automatic = false
            state.setPositionDiscontinuity(DISCONTINUITY_REASON_AUTO_TRANSITION, 0L)
        }
        return state.build()
    }

    private fun expired() = now() - loadedAt >= 25 * 60_000L

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        val remote = receiver ?: return super.handleSetPlayWhenReady(playWhenReady)
        if (playWhenReady == wantsPlay && phase != STATE_IDLE && phase != STATE_ENDED) {
            return Futures.immediateVoidFuture()
        }
        position = currentPosition
        wantsPlay = playWhenReady
        if (playWhenReady && ranOut) {
            goNext()
        } else if (playWhenReady && (phase == STATE_IDLE || phase == STATE_ENDED || loadId != null && expired())) {
            select(if (phase == STATE_ENDED) 0 else position)
        } else if (loadId != null) {
            pendingPlay = playWhenReady
            if (acknowledged && !suspended) {
                phase = STATE_BUFFERING
                waitForReceiver()
                remote.play(playWhenReady)
            }
        }
        return Futures.immediateVoidFuture()
    }

    override fun handlePrepare(): ListenableFuture<*> {
        if (!casting) return super.handlePrepare()
        if (phase == STATE_IDLE) select(position)
        return Futures.immediateVoidFuture()
    }

    override fun handleStop(): ListenableFuture<*> {
        val remote = receiver ?: return super.handleStop()
        position = currentPosition
        phase = STATE_IDLE
        wantsPlay = false
        cancelLoad()
        remote.stop()
        return Futures.immediateVoidFuture()
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        val remote = receiver ?: return super.handleSeek(mediaItemIndex, positionMs, seekCommand)
        if (mediaItemIndex !in 0 until mediaItemCount) return Futures.immediateVoidFuture()
        if (mediaItemIndex != currentMediaItemIndex) {
            local.seekTo(mediaItemIndex, positionMs)
        } else {
            position = positionMs.coerceAtLeast(0)
            if (phase == STATE_ENDED || ranOut || loadId != null && expired()) {
                select(position)
            } else if (loadId != null) {
                pendingSeek = position
                if (acknowledged && !suspended) {
                    phase = STATE_BUFFERING
                    waitForReceiver()
                    remote.seek(position)
                }
            }
        }
        return Futures.immediateVoidFuture()
    }

    override fun handleSetDeviceVolume(deviceVolume: Int, flags: Int): ListenableFuture<*> {
        val remote = receiver ?: return super.handleSetDeviceVolume(deviceVolume, flags)
        remote.volume(deviceVolume.coerceIn(0, 100) / 100f)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetDeviceMuted(muted: Boolean, flags: Int): ListenableFuture<*> {
        val remote = receiver ?: return super.handleSetDeviceMuted(muted, flags)
        remote.mute(muted)
        return Futures.immediateVoidFuture()
    }

    override fun handleIncreaseDeviceVolume(flags: Int) =
        if (casting) handleSetDeviceVolume(deviceVolume + 2, flags) else super.handleIncreaseDeviceVolume(flags)
    override fun handleDecreaseDeviceVolume(flags: Int) =
        if (casting) handleSetDeviceVolume(deviceVolume - 2, flags) else super.handleDecreaseDeviceVolume(flags)
}

@OptIn(UnstableApi::class)
private class CastTimeline(timeline: Timeline) : ForwardingTimeline(timeline) {
    override fun getWindow(index: Int, window: Timeline.Window, projectionUs: Long): Timeline.Window =
        super.getWindow(index, window, projectionUs).apply {
            isSeekable = true
            mediaItem.mediaMetadata.durationMs?.takeIf { it > 0 }?.let { durationUs = it * 1000 }
        }
}
