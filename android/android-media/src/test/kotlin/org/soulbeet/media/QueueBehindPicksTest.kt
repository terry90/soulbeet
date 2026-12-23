package org.soulbeet.media

import android.content.Context
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.ShuffleOrder.DefaultShuffleOrder
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class QueueBehindPicksTest {
    private val player = ExoPlayer.Builder(ApplicationProvider.getApplicationContext<Context>()).build()
    private val waits = mutableListOf<Boolean>()
    private val behind = QueueBehindPicks { waits += it }

    @After
    fun release() = player.release()

    private fun play(ids: String, at: Int, positionMs: Long = 0L, order: IntArray? = null, areNewPicks: Boolean = false) {
        val items = ids.split(' ').map {
            val extras = Bundle().apply { putBoolean(AutoBrowseTree.EXTRA_IS_NEW_PICK, areNewPicks) }
            val metadata = MediaMetadata.Builder().setExtras(extras).build()
            MediaItem.Builder().setMediaId(it).setUri("file:///example/$it.mp3").setMediaMetadata(metadata).build()
        }
        player.setMediaItems(items, at, positionMs)
        player.shuffleModeEnabled = order != null
        if (order != null) player.setShuffleOrder(DefaultShuffleOrder(order, 7))
    }

    /** `a *b c 61`, and in shuffle the turns behind it. */
    private fun comesBack(vararg gone: String): String? = behind.take(gone.toSet())?.run {
        val songs = items.mapIndexed { index, item -> if (index == this.index) "*${item.mediaId}" else item.mediaId }
        val turns = order.joinToString(" ", prefix = " in turn ") { items[it].mediaId }
        songs.joinToString(" ") + " ${positionMs / 1000}" + if (order.isEmpty()) "" else turns
    }

    private fun putAside(gone: Array<String> = emptyArray(), start: () -> Unit): String? {
        start()
        behind.hold(player, player.currentPosition)
        return comesBack(*gone)
    }

    @Test
    fun aSecondPickHasTheSameQueueBehindItAndSoHasOneThatHadNone() {
        play("a b c", at = 1, positionMs = 61_000L)
        assertTrue(behind.hold(player, 61_000L))
        play("x y", at = 0, areNewPicks = true)
        behind.isOver = true
        assertFalse(behind.hold(player, 0L))
        assertTrue(behind.isWaiting && !behind.isOver)
        assertEquals("a *b c 61", comesBack())
        assertEquals(listOf(true, false), waits)

        player.clearMediaItems()
        assertFalse("nothing was there", behind.hold(player, 0L) || behind.isWaiting)
        play("x", at = 0, areNewPicks = true)
        assertFalse("only picks", behind.hold(player, 0L) || behind.isWaiting)
        assertNull(comesBack())
    }

    @Test
    fun songsAddedToThePicksFollowTheQueueInItsOrderOfPlay() {
        play("a b c", at = 1, positionMs = 61_000L, order = intArrayOf(2, 1, 0))
        behind.hold(player, 61_000L)
        play("n b n", at = 0)
        assertFalse(behind.hold(player, 0L))
        assertEquals("a *b c n 61 in turn c b a n", comesBack())
    }

    @Test
    fun aSongThatIsGoneMakesPlaceForTheNextOneInTheOrderOfPlay() {
        fun linear() = play("a b c d", at = 1, positionMs = 61_000L)
        assertEquals("*b d 61", putAside(gone = arrayOf("a", "c", "elsewhere"), ::linear))
        assertEquals("a *c d 0", putAside(gone = arrayOf("b"), ::linear))
        assertEquals("nothing follows", "*a 0", putAside(gone = arrayOf("b", "c", "d"), ::linear))
        assertNull(putAside(gone = arrayOf("a", "b", "c", "d"), ::linear))

        fun shuffled() = play("a b c d", at = 1, positionMs = 61_000L, order = intArrayOf(3, 1, 0, 2))
        assertEquals("a *b c d 61 in turn d b a c", putAside(start = ::shuffled))
        assertEquals("*a c d 0 in turn d a c", putAside(gone = arrayOf("b"), ::shuffled))
        assertEquals("*d 0 in turn d", putAside(gone = arrayOf("a", "b", "c"), ::shuffled))
    }

    @Test
    fun whetherAnythingIsLeftToPlayFollowsTheOrderOfPlay() {
        play("x y z", at = 2)
        assertTrue(QueueBehindPicks.isLast(player))
        player.repeatMode = Player.REPEAT_MODE_ONE
        assertTrue("Next leaves a song that repeats", QueueBehindPicks.isLast(player))
        player.repeatMode = Player.REPEAT_MODE_ALL
        assertFalse(QueueBehindPicks.isLast(player, leaving = listOf(2)))
        assertTrue(QueueBehindPicks.isLast(player, leaving = listOf(0, 1, 2)))
        player.repeatMode = Player.REPEAT_MODE_OFF

        play("x y z", at = 0, order = intArrayOf(1, 0, 2))
        assertFalse(QueueBehindPicks.isLast(player))
        assertTrue("z leaves as well", QueueBehindPicks.isLast(player, leaving = listOf(0, 2)))
    }
}
