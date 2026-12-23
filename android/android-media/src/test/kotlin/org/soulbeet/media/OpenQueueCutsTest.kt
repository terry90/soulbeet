package org.soulbeet.media

import android.content.Context
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class OpenQueueCutsTest {
    private val exo = ExoPlayer.Builder(ApplicationProvider.getApplicationContext<Context>()).build()
    private var state = Player.STATE_READY
    private val player = object : ForwardingPlayer(exo) {
        override fun getPlaybackState() = state
    }
    private var now = 0L
    private val cuts = OpenQueueCuts { now }

    @After
    fun release() = exo.release()

    private fun play(vararg ids: String) {
        exo.setMediaItems(ids.map { MediaItem.Builder().setMediaId(it).setUri("file:///example/$it.mp3").build() })
        exo.playWhenReady = true
    }

    private fun queue() = (0 until exo.mediaItemCount).joinToString(" ") {
        exo.getMediaItemAt(it).mediaId + if (it == exo.currentMediaItemIndex) "*" else ""
    }

    private fun restore(key: String) = cuts.restore(player, key, endlessEnabled = true) { error("not shuffled") }

    private fun args(key: String, edit: Bundle.() -> Unit) = Bundle().apply {
        putString(AutoCustomActions.EXTRA_CUT_KEY, key)
        edit()
    }

    @Test
    fun theCommandSaysWhatLeaves() {
        assertEquals(
            QueuePick.Entry(2, "c"),
            QueuePick.from(
                args("k") {
                    putInt(AutoCustomActions.EXTRA_INDEX, 2)
                    putString(AutoBrowseTree.EXTRA_TRACK_ID, "c")
                },
            ),
        )
        assertEquals(
            QueuePick.Copies("c"),
            QueuePick.from(args("k") { putString(AutoBrowseTree.EXTRA_TRACK_ID, "c") }),
        )
        assertEquals(
            QueuePick.UpNext,
            QueuePick.from(args("k") { putBoolean(AutoCustomActions.EXTRA_CUT_UP_NEXT, true) }),
        )
    }

    @Test
    fun aSecondTapOnTheSameRowTakesNothing() {
        play("a", "b", "c")
        assertTrue(cuts.cut(player, "1", QueuePick.Entry(1, "b")))
        assertFalse(cuts.cut(player, "2", QueuePick.Entry(1, "b")))
        assertFalse(cuts.cut(player, "3", QueuePick.Entry(2, "c")))
        assertEquals("a* c", queue())
        assertEquals(setOf("1"), cuts.keys)
        assertFalse(restore("2"))
        assertTrue(restore("1"))
        assertFalse("only once", restore("1"))
        assertEquals("a* b c", queue())
    }

    @Test
    fun endlessWaitsUntilTheClearedQueueItselfIsOver() {
        play("a", "b", "c", "d")
        cuts.cut(player, "removed", QueuePick.Entry(1, "b"))
        assertFalse(cuts.holdsEndless)
        now = 1_000
        cuts.cut(player, "cleared", QueuePick.UpNext)
        now = 5_000
        cuts.forget("removed")
        assertTrue("the older removal is over, the cleared queue is not", cuts.holdsEndless)
        cuts.forget("cleared")
        assertFalse(cuts.holdsEndless)
    }

    @Test
    fun undoOfAnotherRemovalKeepsEndlessWaiting() {
        play("a", "b", "c", "d")
        cuts.cut(player, "first", QueuePick.UpNext)
        exo.addMediaItem(MediaItem.Builder().setMediaId("x").setUri("file:///example/x.mp3").build())
        cuts.cut(player, "second", QueuePick.UpNext)
        restore("second")
        assertTrue(cuts.holdsEndless)
        restore("first")
        assertFalse(cuts.holdsEndless)
        assertEquals("a* x b c d", queue())
    }

    @Test
    fun aLostAnswerCannotStopEndlessForGood() {
        play("a", "b")
        cuts.cut(player, "cleared", QueuePick.UpNext)
        now = 60_000
        assertFalse(cuts.holdsEndless)
    }

    @Test
    fun nothingReturnsIntoAnotherQueue() {
        play("a", "b", "c")
        cuts.cut(player, "removed", QueuePick.Entry(1, "b"))
        cuts.cut(player, "cleared", QueuePick.UpNext)
        cuts.clear()
        assertEquals(emptySet<String>(), cuts.keys)
        assertFalse(cuts.holdsEndless)
        play("x", "y")
        assertFalse(restore("removed"))
        assertEquals("x* y", queue())
    }

    @Test
    fun afterTheLastSongEndedUndoPlaysOnWithTheNextOne() {
        play("a", "b", "c")
        cuts.cut(player, "cleared", QueuePick.UpNext)
        state = Player.STATE_ENDED
        restore("cleared")
        assertEquals("a b* c", queue())
        assertTrue(exo.playWhenReady)
    }

    @Test
    fun aPausedQueueStaysWhereItIs() {
        play("a", "b", "c")
        exo.playWhenReady = false
        cuts.cut(player, "cleared", QueuePick.UpNext)
        state = Player.STATE_ENDED
        restore("cleared")
        assertEquals("a* b c", queue())
    }
}
