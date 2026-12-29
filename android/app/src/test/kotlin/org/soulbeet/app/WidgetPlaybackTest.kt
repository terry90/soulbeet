package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.ContextWrapper
import android.content.Intent
import android.content.ReceiverCallNotAllowedException
import android.content.ServiceConnection
import android.media.AudioTrack
import android.os.SystemClock
import androidx.glance.GlanceId
import androidx.glance.action.actionParametersOf
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.SessionToken
import androidx.test.core.app.ApplicationProvider
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowAudioTrack
import org.soulbeet.app.widget.WidgetPlayPauseAction
import org.soulbeet.app.widget.WidgetSong
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class, shadows = [WidgetPlaybackTest.TimedAudioTrack::class])
class WidgetPlaybackTest {
    // Robolectric counts every frame written as already played. Limit playback of our
    // 8 kHz file to elapsed test time so it cannot finish between widget presses.
    @Implements(AudioTrack::class)
    class TimedAudioTrack : ShadowAudioTrack() {
        private val startMs = SystemClock.elapsedRealtime()

        @Implementation
        override fun getPlaybackHeadPosition(): Int =
            minOf(super.getPlaybackHeadPosition(), ((SystemClock.elapsedRealtime() - startMs) * 8).toInt())
    }

    @get:Rule val folder = TemporaryFolder()

    private fun until(what: String, done: () -> Boolean) =
        waitForPlayer(what, stepMs = 10L, mostMs = 10_000L, done = done)

    @Test
    fun playRestartsTheLastSongAfterTheQueueEnds() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val song = sampleTrack("song", "Winter Nocturne", "Luma Drift").copy(durationSecs = 40L)
        val size = 16_000 * song.durationSecs.toInt()
        val wav = ByteBuffer.allocate(44 + size).order(ByteOrder.LITTLE_ENDIAN)
            .put("RIFF".toByteArray()).putInt(36 + size).put("WAVEfmt ".toByteArray())
            .putInt(16).putShort(1).putShort(1).putInt(8_000).putInt(16_000).putShort(2).putShort(16)
            .put("data".toByteArray()).putInt(size).array()
        val file = folder.newFile("song.wav").apply { writeBytes(wav) }
        val stub = ConnectRemoteControlTest.StubCoreClient(mapOf(song.id to song))
        SoulbeetCoreProvider.install(object : CoreClient by stub {
            override suspend fun resolvePlaybackSourceWithOffline(
                trackId: String,
                profile: FfiAudioQualityProfile,
                offlineOnly: Boolean,
            ) = FfiPlaybackSource.LocalFile(file.path, "wav", null)
        })
        val repository = SoulbeetMediaRepository.shared
        repository.reset()
        repository.updateEndlessEnabled(false)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
        val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
        shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
        val connecting = MediaController.Builder(app, SessionToken(app, name)).buildAsync()
        try {
            until("the controller connects") { connecting.isDone }
            val player = connecting.get()
            player.setMediaItem(AutoBrowseTree.mapTrack(song, "org.soulbeet.art"))
            player.prepare()
            player.play()
            until("the last song plays") { player.isPlaying }
            player.seekTo(39_950L)
            until("the queue ends") { player.playbackState == Player.STATE_ENDED }
            assertTrue(player.playWhenReady)

            // Glance delivers actions through a BroadcastReceiver. Its context cannot bind a service.
            val receiver = object : ContextWrapper(app) {
                override fun bindService(service: Intent, conn: ServiceConnection, flags: Int): Boolean {
                    throw ReceiverCallNotAllowedException("Cannot bind from a receiver")
                }
            }
            fun press(playing: Boolean) = CoroutineScope(Dispatchers.Main).launch {
                WidgetPlayPauseAction().onAction(receiver, object : GlanceId {}, actionParametersOf(WidgetSong.PLAYING to playing))
            }
            val restart = press(playing = false)
            until("the widget restarts the last song") { restart.isCompleted && player.isPlaying && player.currentPosition < 10_000L }
            val pause = press(playing = true)
            until("the widget pauses") { pause.isCompleted && !player.playWhenReady }
            val resume = press(playing = false)
            until("the widget resumes") { resume.isCompleted && player.isPlaying }
        } finally {
            MediaController.releaseFuture(connecting)
            service.destroy()
            SoulbeetCoreProvider.clear()
            repository.reset()
        }
    }
}
