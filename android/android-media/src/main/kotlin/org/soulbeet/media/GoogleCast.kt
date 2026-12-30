package org.soulbeet.media

import android.content.Context
import android.content.ContextWrapper
import androidx.annotation.Keep
import androidx.annotation.OptIn
import androidx.fragment.app.FragmentActivity
import androidx.media3.common.MediaItem
import androidx.media3.common.util.UnstableApi
import androidx.mediarouter.app.MediaRouteChooserDialogFragment
import androidx.mediarouter.app.MediaRouteControllerDialogFragment
import com.google.android.gms.cast.Cast
import com.google.android.gms.cast.CastMediaControlIntent
import com.google.android.gms.cast.MediaInfo
import com.google.android.gms.cast.MediaLoadRequestData
import com.google.android.gms.cast.MediaMetadata
import com.google.android.gms.cast.MediaSeekOptions
import com.google.android.gms.cast.MediaStatus
import com.google.android.gms.cast.framework.CastContext
import com.google.android.gms.cast.framework.CastOptions
import com.google.android.gms.cast.framework.CastSession
import com.google.android.gms.cast.framework.OptionsProvider
import com.google.android.gms.cast.framework.SessionManagerListener
import com.google.android.gms.cast.framework.SessionProvider
import com.google.android.gms.cast.framework.media.RemoteMediaClient
import com.google.android.gms.common.ConnectionResult
import com.google.android.gms.common.GoogleApiAvailabilityLight
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.asExecutor

@Keep
class SoulbeetCastOptions : OptionsProvider {
    override fun getCastOptions(context: Context): CastOptions = CastOptions.Builder()
        .setReceiverApplicationId(CastMediaControlIntent.DEFAULT_MEDIA_RECEIVER_APPLICATION_ID)
        .setResumeSavedSession(false)
        .setStopReceiverApplicationWhenEndingSession(true)
        .build()

    override fun getAdditionalSessionProviders(context: Context): List<SessionProvider>? = null
}

/** Initialized only from Devices. The media service owns the listener after the sheet closes. */
@OptIn(UnstableApi::class)
internal class GoogleCast(
    private val repository: SoulbeetMediaRepository,
    private val player: () -> OutputPlayer?,
    private val canStart: () -> Boolean,
    private val transfer: (Receiver) -> Unit,
    private val restore: () -> Unit,
) : SessionManagerListener<CastSession> {
    private var cast: CastContext? = null
    private var initializing = false
    private var closed = false
    private var speaker: Speaker? = null

    fun prepare(context: Context) {
        if (closed || cast != null || initializing || !canStart()) return
        val app = context.applicationContext
        runCatching {
            if (GoogleApiAvailabilityLight.getInstance().isGooglePlayServicesAvailable(app) != ConnectionResult.SUCCESS) return
            initializing = true
            CastContext.getSharedInstance(app, Dispatchers.IO.asExecutor()).addOnCompleteListener { task ->
                initializing = false
                if (closed || !task.isSuccessful) return@addOnCompleteListener
                val ready = task.result
                if (ready.mergedSelector == null) return@addOnCompleteListener
                ready.sessionManager.addSessionManagerListener(this, CastSession::class.java)
                cast = ready
                repository.updateCast(true)
            }
        }.onFailure { initializing = false }
    }

    fun open(context: Context) {
        val initialized = cast ?: return
        val activity = generateSequence(context) { (it as? ContextWrapper)?.baseContext }
            .filterIsInstance<FragmentActivity>().firstOrNull() ?: return
        val fragments = activity.supportFragmentManager
        if (fragments.isStateSaved || fragments.findFragmentByTag("cast") != null) return
        if (speaker != null) {
            MediaRouteControllerDialogFragment().show(fragments, "cast")
        } else if (canStart()) {
            val selector = initialized.mergedSelector ?: return
            MediaRouteChooserDialogFragment().apply { routeSelector = selector }.show(fragments, "cast")
        }
    }

    fun volume(level: Float) { speaker?.volume(level.coerceIn(0f, 1f)) }
    fun mute(muted: Boolean) { speaker?.mute(muted) }

    fun end() {
        if (speaker == null) return
        detach()
        cast?.sessionManager?.endCurrentSession(true)
    }

    fun release() {
        closed = true
        end()
        cast?.sessionManager?.removeSessionManagerListener(this, CastSession::class.java)
        repository.updateCast(false)
    }

    private fun detach() {
        val old = speaker ?: return
        speaker = null
        old.close()
        restore()
        repository.updateCast(true)
    }

    override fun onSessionStarted(session: CastSession, id: String) {
        val client = session.remoteMediaClient
        if (client == null || !canStart()) {
            cast?.sessionManager?.endCurrentSession(false)
            return
        }
        detach()
        val remote = Speaker(session, client)
        speaker = remote
        remote.publish()
        transfer(remote)
    }

    override fun onSessionSuspended(session: CastSession, reason: Int) {
        if (speaker?.session === session) player()?.suspendOutput()
    }

    override fun onSessionResumed(session: CastSession, wasSuspended: Boolean) {
        val old = speaker ?: return
        if (old.session !== session) return
        val client = session.remoteMediaClient ?: return end()
        old.attach(client)
        player()?.resumeOutput()
        old.status()
    }

    override fun onSessionEnded(session: CastSession, error: Int) {
        if (speaker?.session === session) detach()
    }

    override fun onSessionResumeFailed(session: CastSession, error: Int) = onSessionEnded(session, error)
    override fun onSessionStarting(session: CastSession) = Unit
    override fun onSessionStartFailed(session: CastSession, error: Int) = Unit
    override fun onSessionEnding(session: CastSession) = Unit
    override fun onSessionResuming(session: CastSession, id: String) = Unit

    private inner class Speaker(val session: CastSession, private var client: RemoteMediaClient) : Receiver {
        private var id: String? = null
        private var owned = false
        override var volume = 0f
        override var muted = false
        private val events = object : RemoteMediaClient.Callback() {
            override fun onStatusUpdated() = status()
        }
        private val device = object : Cast.Listener() {
            override fun onVolumeChanged() = publish()
            override fun onDeviceNameChanged() = publish()
        }

        init {
            session.addCastListener(device)
            client.registerCallback(events)
        }

        fun attach(next: RemoteMediaClient) {
            if (client === next) return
            client.unregisterCallback(events)
            client = next
            client.registerCallback(events)
        }

        fun close() {
            client.unregisterCallback(events)
            session.removeCastListener(device)
        }

        fun publish() {
            if (speaker !== this) return
            volume = runCatching { session.volume.toFloat().coerceIn(0f, 1f) }.getOrDefault(volume)
            muted = runCatching { session.isMute }.getOrDefault(muted)
            repository.updateCast(true, session.castDevice?.friendlyName ?: "Google Cast", volume, muted)
            player()?.volumeChanged()
        }

        fun status() {
            if (speaker !== this) return
            val key = id ?: return
            val current = client.mediaStatus ?: return
            val content = current.mediaInfo?.contentId
            if (content != key) {
                if (owned && content != null) {
                    // Another sender has replaced our song. Leave its playback alone.
                    detach()
                    cast?.sessionManager?.endCurrentSession(false)
                }
                return
            }
            owned = true
            val state = when (current.playerState) {
                MediaStatus.PLAYER_STATE_PLAYING -> ReceiverState.PLAYING
                MediaStatus.PLAYER_STATE_PAUSED -> ReceiverState.PAUSED
                MediaStatus.PLAYER_STATE_BUFFERING, MediaStatus.PLAYER_STATE_LOADING -> ReceiverState.WAITING
                MediaStatus.PLAYER_STATE_IDLE -> when (current.idleReason) {
                    MediaStatus.IDLE_REASON_FINISHED -> ReceiverState.FINISHED
                    MediaStatus.IDLE_REASON_ERROR -> ReceiverState.FAILED
                    MediaStatus.IDLE_REASON_CANCELED, MediaStatus.IDLE_REASON_INTERRUPTED -> {
                        detach()
                        cast?.sessionManager?.endCurrentSession(false)
                        return
                    }
                    else -> return
                }
                else -> return
            }
            player()?.received(key, state, client.approximateStreamPosition)
        }

        override fun load(id: String, source: CastSource, item: MediaItem, position: Long, play: Boolean) {
            this.id = id
            owned = false
            val track = item.mediaMetadata
            val meta = MediaMetadata(MediaMetadata.MEDIA_TYPE_MUSIC_TRACK).apply {
                track.title?.let { putString(MediaMetadata.KEY_TITLE, it.toString()) }
                track.artist?.let { putString(MediaMetadata.KEY_ARTIST, it.toString()) }
                track.albumTitle?.let { putString(MediaMetadata.KEY_ALBUM_TITLE, it.toString()) }
            }
            val info = MediaInfo.Builder(id)
                .setContentUrl(source.url)
                .setContentType(source.mime)
                .setStreamType(MediaInfo.STREAM_TYPE_BUFFERED)
                .setMetadata(meta)
            track.durationMs?.takeIf { it > 0 }?.let(info::setStreamDuration)
            val request = MediaLoadRequestData.Builder().setMediaInfo(info.build())
                .setCurrentTime(position).setAutoplay(play).build()
            client.load(request).setResultCallback { result ->
                if (speaker !== this || this.id != id) return@setResultCallback
                if (!result.status.isSuccess) player()?.received(id, ReceiverState.FAILED, position)
                else status()
            }
        }

        override fun volume(level: Float) { runCatching { session.volume = level.toDouble() } }
        override fun mute(muted: Boolean) { runCatching { session.isMute = muted } }
        override fun play(play: Boolean) { runCatching { if (play) client.play() else client.pause() } }
        override fun seek(position: Long) {
            runCatching { client.seek(MediaSeekOptions.Builder().setPosition(position).build()) }
        }
        override fun stop() {
            id = null
            runCatching { client.stop() }
        }
    }
}
