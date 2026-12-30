package org.soulbeet.media

import android.app.Application
import android.net.Uri
import android.os.Bundle
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaSession
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.runTest
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.util.ReflectionHelpers
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.time.Duration

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = CastTransferTest.Library::class)
class CastTransferTest {
    class Library : Application(), CastLibrary {
        val announced = mutableListOf<String>()
        override suspend fun castUrl(core: CoreClient, song: String, raw: Boolean) = "test"
        override suspend fun announceCast(core: CoreClient, song: String, playId: String): Boolean {
            delay(1_000)
            val current = SoulbeetMediaRepository.shared.playbackState.value
            if (!current.isPlaying || current.activePlay?.playId != playId) return false
            announced += song
            return true
        }
    }

    @Test
    fun theSessionFollowsTheSpeakerAndReturnsPausedAtItsLastPosition() = transfer()

    @Test
    fun aPauseDuringSessionLookupDefersTheAnnouncementUntilMusicResumes() = transfer(interrupt = true)

    @Test
    fun aDiscoveryPreviewNeverMakesANormalAnnouncement() = transfer(preview = true)

    private fun transfer(interrupt: Boolean = false, preview: Boolean = false) = runTest {
        val repo = SoulbeetMediaRepository.shared
        repo.reset()
        val core = FakeCoreClient()
        val track = FakeCoreClient.sampleTrack("song", isDiscovery = preview)
        core.tracksById["song"] = track
        SoulbeetCoreProvider.install(core)
        val controller = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val service = controller.get()
            val caller = MediaSession.ControllerInfo.createTestOnlyControllerInfo(
                service.packageName, 1, 1, 1, 1, true, Bundle.EMPTY,
            )
            val session = requireNotNull(service.onGetSession(caller))
            val local = session.player
            local.setMediaItem(AutoBrowseTree.mapTrack(track, "test", mediaUri = Uri.parse("soulbeet://track/song")), 2_500)
            local.playWhenReady = true
            val main = shadowOf(Looper.getMainLooper())
            main.idle()
            val loads = mutableListOf<String>()
            val speaker = object : Receiver {
                override val volume = 0.5f
                override val muted = false
                override fun volume(level: Float) = Unit
                override fun mute(muted: Boolean) = Unit
                override fun load(id: String, source: CastSource, item: MediaItem, position: Long, play: Boolean) {
                    assertTrue(play)
                    assertEquals(2_500, position)
                    loads += id
                }
                override fun play(play: Boolean) = Unit
                override fun seek(position: Long) = Unit
                override fun stop() = Unit
            }
            repo.updateCast(true, "Kitchen")
            ReflectionHelpers.callInstanceMethod<Unit>(service, "startCast", ReflectionHelpers.ClassParameter.from(Receiver::class.java, speaker))
            main.idle()
            val output = ReflectionHelpers.getField<OutputPlayer>(service, "player")
            assertNotSame(local, session.player)
            assertFalse(local.playWhenReady)
            assertEquals(Player.STATE_IDLE, local.playbackState)
            output.received(loads.single(), ReceiverState.PLAYING, 2_500)
            if (interrupt) {
                main.idleFor(Duration.ofMillis(500))
                session.player.pause()
                output.received(loads.single(), ReceiverState.PAUSED, 3_000)
                main.idleFor(Duration.ofSeconds(2))
                assertTrue((service.application as Library).announced.isEmpty())
                session.player.play()
                output.received(loads.single(), ReceiverState.PLAYING, 3_000)
            }
            main.idleFor(Duration.ofSeconds(4))
            assertTrue(session.player.isPlaying)
            session.player.pause()
            output.received(loads.single(), ReceiverState.PAUSED, 30_000)
            ReflectionHelpers.callInstanceMethod<Unit>(service, "stopCast")
            assertSame(local, session.player)
            assertFalse(local.playWhenReady)
            assertEquals(30_000, local.currentPosition)
            assertEquals(30_000L, service.takeStreamResumePosition(Timeline.Window(), streaming = true))
            assertEquals(if (preview) emptyList() else listOf("song"), (service.application as Library).announced)
        } finally {
            controller.destroy()
            PlaybackSessionStore.awaitPendingSave()
            SoulbeetCoreProvider.clear()
            repo.reset()
        }
    }
}
