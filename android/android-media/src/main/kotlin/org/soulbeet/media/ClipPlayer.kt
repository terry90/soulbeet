package org.soulbeet.media

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.AudioRouting
import android.media.AudioTrack
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.core.content.ContextCompat
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.analytics.AnalyticsListener
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink.AudioTrackProvider
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy
import okhttp3.OkHttpClient
import org.soulbeet.core.FfiClipReport

/** What makes the previews of songs outside the library sound. Main thread only. */
interface ClipSound {
    /**
     * Loads [address] and stays silent. [report] hears what becomes of it, and says of a clip that
     * plays whether it may be heard.
     */
    fun start(attempt: ULong, address: String, report: (FfiClipReport) -> Boolean)

    fun sound(attempt: ULong)

    /** With [another] on its way the music of other apps stays silent. */
    fun stop(attempt: ULong, another: Boolean)
}

/**
 * Plays one preview, beside the queue and its service, which never hear of it. It streams, keeps
 * nothing and has no notification.
 */
@OptIn(UnstableApi::class)
class ClipPlayer(
    private val context: Context,
    http: () -> OkHttpClient = { SoulbeetHttp.default.newBuilder().followRedirects(false).build() },
) : ClipSound {
    private class Live(val attempt: ULong, val player: ExoPlayer, val report: (FfiClipReport) -> Boolean)

    private val http by lazy(http)
    private val main = Handler(Looper.getMainLooper())
    private val output = ClipOutput(context, main) { live?.report?.invoke(FfiClipReport.INTERRUPTED) }
    private var live: Live? = null

    internal val playing: ExoPlayer? get() = live?.player

    override fun start(attempt: ULong, address: String, report: (FfiClipReport) -> Boolean) {
        live?.player?.release()
        output.watch()
        val player = newPlayer()
        live = Live(attempt, player, report)
        player.volume = 0f
        player.addListener(object : Player.Listener {
            override fun onPlaybackStateChanged(state: Int) {
                when (state) {
                    Player.STATE_READY -> if (!player.playWhenReady) report(FfiClipReport.READY)
                    Player.STATE_ENDED -> report(FfiClipReport.ENDED)
                }
            }

            override fun onPlayerError(error: PlaybackException) {
                report(FfiClipReport.FAILED)
            }
        })
        player.addAnalyticsListener(object : AnalyticsListener {
            // The first moment in which the output takes the samples. Until then nothing can be heard.
            override fun onAudioPositionAdvancing(eventTime: AnalyticsListener.EventTime, playoutStartSystemTimeMs: Long) {
                if (!report(FfiClipReport.SOUNDING)) return
                player.volume = 1f
                live?.takeIf { it.player === player }?.let(::watch)
            }
        })
        player.setMediaItem(MediaItem.fromUri(address))
        player.prepare()
    }

    override fun sound(attempt: ULong) {
        val clip = live?.takeIf { it.attempt == attempt } ?: return
        if (output.take()) clip.player.play() else clip.report(FfiClipReport.FAILED)
    }

    override fun stop(attempt: ULong, another: Boolean) {
        val clip = live?.takeIf { it.attempt == attempt } ?: return
        live = null
        clip.player.release()
        if (!another) output.letGo()
    }

    /** Reports a clip that comes no further, so that the music does not wait for it. */
    private fun watch(clip: Live) {
        var place = C.TIME_UNSET
        var sinceMs = 0L
        object : Runnable {
            override fun run() {
                if (live !== clip) return
                val now = SystemClock.elapsedRealtime()
                if (clip.player.currentPosition != place) {
                    place = clip.player.currentPosition
                    sinceMs = now
                }
                val leftMs = sinceMs + STILL_MS - now
                if (leftMs <= 0) clip.report(FfiClipReport.FAILED) else main.postDelayed(this, minOf(leftMs, LOOK_MS))
            }
        }.run()
    }

    private fun newPlayer(): ExoPlayer {
        val sources = ProgressiveMediaSource.Factory(OkHttpDataSource.Factory(http))
            .setLoadErrorHandlingPolicy(NoSecondTry)
        val tracks = AudioTrackProvider { config, attributes, session ->
            AudioTrackProvider.DEFAULT.getAudioTrack(config, attributes, session).also(output::follow)
        }
        val renderers = object : DefaultRenderersFactory(context) {
            override fun buildAudioSink(context: Context, enableFloatOutput: Boolean, enableAudioTrackPlaybackParams: Boolean): AudioSink =
                DefaultAudioSink.Builder(context).setAudioTrackProvider(tracks).build()
        }
        return ExoPlayer.Builder(context, renderers, sources)
            .setLoadControl(DefaultLoadControl.Builder().setBufferDurationsMs(CLIP_MS, CLIP_MS, ENOUGH_MS, ENOUGH_MS).build())
            .setAudioAttributes(CLIP_AUDIO, /* handleAudioFocus = */ false)
            .build()
    }

    private companion object {
        const val CLIP_MS = 30_000
        /** The start may not wait for more. */
        const val ENOUGH_MS = 500
        const val STILL_MS = 1_500L
        const val LOOK_MS = 100L
    }
}

/** Only the listener tries again. */
@OptIn(UnstableApi::class)
private object NoSecondTry : DefaultLoadErrorHandlingPolicy(/* minimumLoadableRetryCount = */ 0) {
    override fun getRetryDelayMsFor(info: LoadErrorHandlingPolicy.LoadErrorInfo) = C.TIME_UNSET
}

@OptIn(UnstableApi::class)
private val CLIP_AUDIO = AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build()

/** The sound of the phone while a preview has it. [onLost] hears when something else takes or moves it. */
@OptIn(UnstableApi::class)
private class ClipOutput(private val context: Context, private val main: Handler, private val onLost: () -> Unit) {
    private val audio = context.getSystemService(AudioManager::class.java)
    private var isWatching = false
    private var isTaken = false
    private val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
        .setAudioAttributes(CLIP_AUDIO.audioAttributesV21.audioAttributes)
        .setOnAudioFocusChangeListener(
            { change ->
                if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) onLost()
            },
            main,
        )
        .build()
    private val unplugged = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = onLost()
    }

    fun watch() {
        if (isWatching) return
        isWatching = true
        val filter = IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY)
        ContextCompat.registerReceiver(context, unplugged, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
    }

    /** The first output that [track] names is the one it began on. */
    fun follow(track: AudioTrack) {
        var first = track.routedDevice
        track.addOnRoutingChangedListener(
            AudioRouting.OnRoutingChangedListener { routing ->
                val device = routing.routedDevice ?: return@OnRoutingChangedListener
                if (first == null) first = device else if (first != device && isWatching) onLost()
            },
            main,
        )
    }

    fun take(): Boolean {
        if (!isTaken) isTaken = audio.requestAudioFocus(request) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        return isTaken
    }

    fun letGo() {
        if (isTaken) audio.abandonAudioFocusRequest(request)
        if (isWatching) context.unregisterReceiver(unplugged)
        isTaken = false
        isWatching = false
    }
}
