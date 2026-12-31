package org.soulbeet.media

import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.time.Duration

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class OutputPlayerTest {
    private val scope = CoroutineScope(Dispatchers.Main.immediate)
    private val main = shadowOf(Looper.getMainLooper())
    private val commands = mutableListOf<String>()
    private val requests = mutableListOf<String>()
    private val loads = mutableListOf<String>()
    private val transitions = mutableListOf<Int>()
    private lateinit var player: OutputPlayer
    private lateinit var local: ExoPlayer
    private var clock = 0L
    private var failures = 0
    private var resolving: suspend () -> Unit = {}
    private val receiver = object : Receiver {
        override val volume = 0.3f
        override val muted = false
        override fun volume(level: Float) { commands += "volume $level" }
        override fun mute(muted: Boolean) { commands += "mute $muted" }
        override fun load(id: String, source: CastSource, item: MediaItem, position: Long, play: Boolean) {
            commands += "load ${AutoBrowseTree.resolveTrackId(item)} $position $play"
            loads += id
        }
        override fun play(play: Boolean) { commands += "play $play" }
        override fun seek(position: Long) { commands += "seek $position" }
        override fun stop() { commands += "stop" }
    }

    private fun song(id: String) = AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack(id), "test", mediaUri = android.net.Uri.parse("soulbeet://track/$id"))
    private fun report(state: ReceiverState, position: Long, id: String = loads.last()) =
        player.received(id, state, position)

    @Before
    fun open() {
        local = ExoPlayer.Builder(ApplicationProvider.getApplicationContext()).build()
        local.setMediaItems(listOf(song("a"), song("a"), song("b")), 1, 3_000)
        local.playWhenReady = true
        player = OutputPlayer(local, scope, { song, convert ->
            requests += "$song $convert"
            resolving()
            CastSource("test", "audio/mpeg", convert)
        }, { failures++ }, { clock })
        player.addListener(object : Player.Listener {
            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) { transitions += reason }
        })
        player.connect(receiver, 10_000)
    }

    @After
    fun close() {
        player.disconnect()
        scope.cancel()
        local.release()
    }

    @Test
    fun changesToTheQueueOrVolumeNeverRewindTheSpeaker() {
        main.idle()
        assertEquals(listOf("load a 10000 true"), commands)
        assertFalse(local.playWhenReady)
        assertEquals(Player.STATE_IDLE, local.playbackState)
        assertFalse(player.isPlaying)
        report(ReceiverState.PLAYING, 10_000)
        main.idleFor(Duration.ofSeconds(20))
        val at = player.currentPosition
        assertTrue(at >= 30_000)
        player.volumeChanged()
        player.moveMediaItem(2, 0)
        assertEquals(at, player.currentPosition)
        assertEquals(2, player.currentMediaItemIndex)
        assertEquals(1, requests.size)
        player.disconnect()
        assertEquals(at, local.currentPosition)
        assertFalse(local.playWhenReady)
    }

    @Test
    fun pausedAndSeekDuringReconnectAreAppliedWithoutReload() {
        main.idle()
        report(ReceiverState.PLAYING, 10_000)
        player.suspendOutput()
        player.pause()
        player.seekTo(18_000L)
        player.resumeOutput()
        report(ReceiverState.PLAYING, 11_000)
        assertEquals(listOf("load a 10000 true", "seek 18000", "play false"), commands)
        report(ReceiverState.PAUSED, 18_000)
        assertFalse(player.isPlaying)
        assertEquals(Player.STATE_READY, player.playbackState)
        assertEquals(18_000, player.currentPosition)
        assertEquals(1, requests.size)
    }

    @Test
    fun pauseBeforeResolutionThenSkipAndIgnoreThePreviousOccurrence() {
        player.pause()
        player.seekTo(12_000)
        main.idle()
        assertEquals(listOf("load a 12000 false"), commands)
        val old = loads.single()
        report(ReceiverState.PAUSED, 12_000)
        player.seekToPreviousMediaItem()
        main.idle()
        assertEquals(0, player.currentMediaItemIndex)
        assertEquals(2, loads.size)
        assertNotEquals(old, loads.last())
        report(ReceiverState.PLAYING, 12_500, old)
        report(ReceiverState.FINISHED, 120_000, old)
        assertFalse(player.isPlaying)
        assertEquals(0, player.currentMediaItemIndex)
        report(ReceiverState.PAUSED, 0)
        player.play()
        report(ReceiverState.PLAYING, 1_000)
        assertTrue(player.isPlaying)
        report(ReceiverState.FINISHED, 120_000)
        main.idle()
        assertEquals(1, player.currentMediaItemIndex)
        assertEquals(Player.MEDIA_ITEM_TRANSITION_REASON_AUTO, transitions.last())
        assertEquals(3, loads.size)
    }

    @Test
    fun repeatAndLongPauseIssueFreshTicketsWhileOrdinarySeeksDoNot() {
        main.idle()
        report(ReceiverState.PLAYING, 20_000)
        player.repeatMode = Player.REPEAT_MODE_ONE
        report(ReceiverState.FINISHED, 120_000)
        main.idle()
        assertEquals(Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT, transitions.last())
        assertEquals(2, requests.size)
        report(ReceiverState.PLAYING, 1_000)
        player.seekTo(42_000)
        report(ReceiverState.PLAYING, 42_000)
        player.pause()
        report(ReceiverState.PAUSED, 42_000)
        assertEquals(2, requests.size)
        clock += 1_800_000
        player.play()
        main.idle()
        assertEquals(3, requests.size)
        assertEquals("load a 42000 true", commands.last())
    }

    @Test
    fun reconnectDoesNotRestartAStoppedOrFinishedQueue() {
        main.idle()
        player.stop()
        player.suspendOutput()
        player.resumeOutput()
        main.idle()
        assertEquals(1, loads.size)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        player.seekTo(2, 0)
        player.play()
        main.idle()
        report(ReceiverState.PLAYING, 1_000)
        report(ReceiverState.FINISHED, 120_000)
        player.suspendOutput()
        player.resumeOutput()
        main.idle()
        assertEquals(2, loads.size)
        assertEquals(Player.STATE_ENDED, player.playbackState)
    }

    /** The speaker plays [at] of the current song when it is told to pause, and the song ends first. */
    private fun pausedTooLate(at: Long) {
        main.idle()
        report(ReceiverState.PLAYING, at)
        player.pause()
        report(ReceiverState.PLAYING, at + 100)
        report(ReceiverState.FINISHED, 0)
        main.idleFor(Duration.ofSeconds(40))
        assertEquals("nothing is broken", 0, failures)
        assertFalse(player.playWhenReady)
        assertEquals(Player.STATE_READY, player.playbackState)
        assertEquals(player.duration, player.currentPosition)
    }

    @Test
    fun aSongThatEndsBeforeItsPauseArrivesIsFollowedByTheNextOnPlay() {
        pausedTooLate(119_900)
        assertEquals("the next one waits for Play", 1, loads.size)
        assertEquals(1, player.currentMediaItemIndex)
        player.play()
        main.idle()
        assertEquals("load b 0 true", commands.last())
        assertEquals(Player.MEDIA_ITEM_TRANSITION_REASON_AUTO, transitions.last())
        report(ReceiverState.PLAYING, 0)

        pausedTooLate(119_900)
        player.play()
        main.idle()
        assertEquals("it was the last one", Player.STATE_ENDED, player.playbackState)
        assertEquals(2, loads.size)
    }

    @Test
    fun anotherPlaceInASongThatEndedBeforeItsPauseArrivedIsPlayed() {
        pausedTooLate(119_900)
        player.seekTo(20_000)
        main.idle()
        assertEquals("load a 20000 false", commands.last())
        report(ReceiverState.PAUSED, 20_000)
        player.play()
        assertEquals("play true", commands.last())
    }

    @Test
    fun aLostConnectionDoesNotReloadASongThatEndedBeforeItsPauseArrived() {
        pausedTooLate(119_900)
        player.suspendOutput()
        player.resumeOutput()
        main.idle()
        assertEquals(1, loads.size)
        assertEquals(Player.STATE_READY, player.playbackState)

        player.suspendOutput()
        player.play()
        main.idle()
        assertEquals("nobody to tell yet", 1, loads.size)
        player.resumeOutput()
        main.idle()
        assertEquals("load b 0 true", commands.last())
        assertEquals(2, loads.size)
    }

    @Test
    fun aSupersededRequestCannotFailTheNewSong() {
        resolving = {
            try {
                kotlinx.coroutines.awaitCancellation()
            } finally {
                throw java.io.IOException()
            }
        }
        main.idle()
        resolving = {}
        player.seekToNextMediaItem()
        main.idle()
        assertEquals(listOf("load b 0 true"), commands)
        assertEquals(0, failures)
    }

    @Test
    fun anUnchangedPlayIntentDoesNotInterruptMusic() {
        main.idle()
        report(ReceiverState.PLAYING, 10_000)
        player.play()
        assertTrue(player.isPlaying)
        assertEquals(1, commands.size)
    }

    @Test
    fun repeatedBufferingUpdatesDoNotPreventTimeout() {
        main.idle()
        repeat(4) {
            main.idleFor(Duration.ofSeconds(8))
            report(ReceiverState.WAITING, 0)
        }
        assertEquals(1, failures)
    }

    @Test
    fun failureTriesOneConversionAndNeverStartsThePhone() {
        main.idle()
        report(ReceiverState.FAILED, 0)
        main.idle()
        report(ReceiverState.FAILED, 0)
        assertEquals(listOf("a false", "a true"), requests)
        assertEquals(1, failures)
        assertFalse(local.playWhenReady)
    }
}
