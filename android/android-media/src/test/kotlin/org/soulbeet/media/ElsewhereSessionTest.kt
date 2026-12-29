package org.soulbeet.media

import android.app.ForegroundServiceStartNotAllowedException
import android.app.Notification
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.os.Looper
import android.util.Base64
import androidx.annotation.OptIn
import androidx.media3.common.DeviceInfo
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadow.api.Shadow
import org.robolectric.shadows.ShadowService
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** The notification and the lock screen while the phone controls another device. */
@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ElsewhereSessionTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val acts = mutableListOf<ElsewhereAct>()
    private var at = 61_000L

    private val song = MediaPlaybackUiState(
        currentTrackId = "s1", title = "Paper Lanterns", artist = "Static Harbor", isPlaying = true, durationMs = 180_000L,
    )

    private fun kitchen(song: MediaPlaybackUiState = this.song, muted: Boolean = false) =
        ElsewherePlayback(song, "Playing on Kitchen · Static Harbor", 0.4f, { at }, acts::add, muted)

    private fun looks() = shadowOf(Looper.getMainLooper()).idle()

    private fun waitFor(what: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(10)
        looks()
        while (!what() && System.nanoTime() < end) {
            Thread.sleep(5)
            looks()
        }
        assertTrue(what())
    }

    @After
    fun reset() = SoulbeetMediaRepository.shared.reset()

    @Test
    fun systemMuteCommandsReachTheRemotePlayer() {
        val player = ElsewherePlayer(kitchen(), "art")
        player.setDeviceMuted(true, 0)
        assertFalse(player.isDeviceMuted)
        player.show(kitchen(muted = true))
        assertTrue(player.isDeviceMuted)
        player.setDeviceMuted(false, 0)
        player.show(kitchen())
        assertFalse(player.isDeviceMuted)
        assertEquals(40, player.deviceVolume)
        assertEquals(listOf(ElsewhereAct.Mute(true), ElsewhereAct.Mute(false)), acts)
        player.release()
    }

    @Test
    fun itSaysWhereTheMusicPlaysAndEveryPressGoesThere() {
        val player = ElsewherePlayer(kitchen(), "art")
        assertEquals("Paper Lanterns", player.mediaMetadata.title)
        assertEquals("Playing on Kitchen · Static Harbor", player.mediaMetadata.artist)
        assertTrue(player.isPlaying)
        assertEquals(61_000L, player.currentPosition)
        assertEquals("the system must not say that it plays on the phone", DeviceInfo.PLAYBACK_TYPE_REMOTE, player.deviceInfo.playbackType)
        assertEquals(40, player.deviceVolume)

        player.pause()
        player.pause()
        player.seekToNext()
        player.seekToPrevious()
        player.seekTo(90_000L)
        player.increaseDeviceVolume(0)
        assertEquals(
            listOf(
                ElsewhereAct.Play(false), ElsewhereAct.Play(false), ElsewhereAct.Next, ElsewhereAct.Previous,
                ElsewhereAct.SeekTo(90_000L), ElsewhereAct.Volume(0.45f),
            ),
            acts,
        )
        assertTrue("it still plays there until the device says otherwise", player.isPlaying)
        player.show(kitchen(song.copy(isPlaying = false)))
        assertFalse(player.isPlaying)
    }

    @Test
    fun aJumpInsideTheSongMovesThePosition() {
        val player = ElsewherePlayer(kitchen(), "art")
        var jumps = 0
        player.addListener(object : Player.Listener {
            override fun onPositionDiscontinuity(old: Player.PositionInfo, new: Player.PositionInfo, reason: Int) {
                jumps++
            }
        })
        player.show(kitchen())
        looks()
        assertEquals(0, jumps)
        at = 120_000L
        player.show(kitchen())
        looks()
        assertEquals(1, jumps)
        assertEquals(120_000L, player.currentPosition)
    }

    @Test
    fun theButtonsAreAboutTheSongThatIsShown() {
        val there = kitchen(song.copy(isPendingDiscovery = true, librarySecondaryAction = LibrarySecondaryAction.DISLIKE_SKIP))
        val session = ElsewhereSession(context, there, openApp = null)
        val controller = MediaController.Builder(context, session.session.token).buildAsync()
        waitFor { controller.isDone }
        fun press(name: String) = controller.get().run {
            sendCustomCommand(checkNotNull(customLayout.first { it.displayName == name }.sessionCommand), android.os.Bundle.EMPTY)
        }
        val drop = checkNotNull(controller.get().customLayout.first { it.displayName == "Drop" }.sessionCommand)
        press("Keep")
        press("Drop")
        looks()
        waitFor { acts == listOf(ElsewhereAct.Keep, ElsewhereAct.Drop) }

        session.show(kitchen(song.copy(currentTrackId = "s2")))
        waitFor { controller.get().customLayout.map { it.displayName.toString() } == listOf("Add to favorites") }
        controller.get().sendCustomCommand(drop, android.os.Bundle.EMPTY)
        press("Add to favorites")
        waitFor { acts.size == 3 }
        assertEquals("the earlier Drop is not about this song", ElsewhereAct.Favorite, acts.last())
        controller.get().release()
        session.release()
    }

    @Test
    fun theHeartOfASeasonalSongSaysWhatItDidThere() {
        val seasonal = song.copy(isSeasonal = true)
        val session = ElsewhereSession(context, kitchen(seasonal), openApp = null)
        val controller = MediaController.Builder(context, session.session.token).buildAsync()
        waitFor { controller.isDone }
        val phone = controller.get()
        fun line() = phone.mediaMetadata.artist.toString()
        val heart = phone.customLayout.single()
        assertEquals("Add to favorites and library", heart.displayName)

        phone.sendCustomCommand(checkNotNull(heart.sessionCommand), android.os.Bundle.EMPTY)
        waitFor { acts == listOf(ElsewhereAct.Favorite) }
        assertEquals("nothing is saved yet", "Playing on Kitchen · Static Harbor", line())
        session.show(kitchen(song.copy(isStarred = true)))
        waitFor { line() == "Added to favorites and your library" }
        shadowOf(Looper.getMainLooper()).idleFor(PassingWords.SHOWN_MS, TimeUnit.MILLISECONDS)
        waitFor { line() == "Playing on Kitchen · Static Harbor" }

        session.show(kitchen(seasonal))
        session.show(kitchen(song.copy(isStarred = true)))
        looks()
        assertEquals("nobody pressed here", "Playing on Kitchen · Static Harbor", line())
        phone.release()
        session.release()
    }

    @Test
    fun theNotificationFollowsTheDeviceAndGoesWithIt() {
        val repository = SoulbeetMediaRepository.shared
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        val shown = shadowOf(context.getSystemService(NotificationManager::class.java))
        fun title() = shown.allNotifications.singleOrNull()?.extras?.getCharSequence("android.title")?.toString()
        try {
            looks()
            assertNull(title())
            repository.elsewhere.value = kitchen()
            waitFor { title() == "Paper Lanterns" }
            assertEquals(
                "Playing on Kitchen · Static Harbor",
                shown.allNotifications.single().extras.getCharSequence("android.text").toString(),
            )
            repository.elsewhere.value = kitchen(song.copy(currentTrackId = "s2", title = "Low Water"))
            waitFor { title() == "Low Water" }
            repository.elsewhere.value = ElsewherePlayback(
                MediaPlaybackUiState(title = "Nothing playing on Kitchen"), "", 0.4f, { 0L }, acts::add,
            )
            waitFor { title() == "Nothing playing on Kitchen" }
            assertEquals("nothing to press", 0, shown.allNotifications.single().actions.orEmpty().size)
            repository.elsewhere.value = null
            waitFor { title() == null }
        } finally {
            service.destroy()
        }
    }

    /** The other device starts to play while the listener is in another app. */
    @Test
    @Config(shadows = [HiddenAppService::class])
    fun aRefusedForegroundStillShowsTheNewSongAndItsLateCover() {
        val repository = SoulbeetMediaRepository.shared
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        val shown = shadowOf(context.getSystemService(NotificationManager::class.java))
        val png = File(context.cacheDir, "cover_art/c2.png").apply {
            checkNotNull(parentFile).mkdirs()
            writeBytes(Base64.decode(DOT, Base64.DEFAULT))
        }
        val coverArrives = CountDownLatch(1)
        val covers = context.contentResolver.acquireContentProviderClient(CoverArtContentProvider.authorityFor(context))
            ?.localContentProvider as CoverArtContentProvider
        covers.coreClientProvider = {
            coverArrives.await(10, TimeUnit.SECONDS)
            FakeCoreClient().apply { coverArtPaths["c2"] = png.absolutePath }
        }
        fun notification() = shown.allNotifications.singleOrNull()
        fun title() = notification()?.extras?.getCharSequence("android.title")?.toString()
        try {
            repository.elsewhere.value = kitchen(song.copy(isPlaying = false))
            waitFor { title() == "Paper Lanterns" }
            Shadow.extract<HiddenAppService>(service.get()).isHidden = true

            repository.elsewhere.value = kitchen(song.copy(currentTrackId = "s2", title = "Low Water", coverArtId = "c2"))
            waitFor { title() == "Low Water" }
            assertNull(notification()?.getLargeIcon())
            coverArrives.countDown()
            waitFor { notification()?.getLargeIcon() != null }
            assertEquals("Low Water", title())
        } finally {
            coverArrives.countDown()
            repository.elsewhere.value = null
            service.destroy()
        }
    }

    private companion object {
        const val DOT = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
    }
}

/** From Android 12 on nobody may start a service in the foreground while the app is not visible. */
@Implements(Service::class)
class HiddenAppService : ShadowService() {
    var isHidden = false

    private fun refuse() {
        if (isHidden) throw ForegroundServiceStartNotAllowedException("not visible")
    }

    @Implementation
    override fun startForeground(id: Int, notification: Notification?) {
        refuse()
        super.startForeground(id, notification)
    }

    @Implementation
    override fun startForeground(id: Int, notification: Notification?, type: Int) {
        refuse()
        super.startForeground(id, notification, type)
    }
}
