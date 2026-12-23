package org.soulbeet.media

import android.content.Context
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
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
    private val behind = QueueBehindPicks()

    @After
    fun release() = player.release()

    private fun song(id: String, label: String?): MediaItem = MediaItem.Builder()
        .setMediaId(id)
        .setUri("file:///example/$id.mp3")
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setExtras(Bundle().apply { putString(AutoBrowseTree.EXTRA_SOURCE_LABEL, label) })
                .build(),
        )
        .build()

    private fun play(ids: String, at: Int, positionMs: Long = 0L, label: String? = "Album") {
        player.setMediaItems(ids.split(' ').map { song(it, label) }, at, positionMs)
        behind.queueChanged(player, cut = false)
    }

    private fun preview(ids: String, at: Int = 0) {
        behind.hold(player, player.currentPosition)
        play(ids, at, label = AutoBrowseTree.NEW_PICKS_LABEL)
    }

    private fun QueueBehindPicks.Kept.ids() = items.joinToString(" ") { it.mediaId }

    @Test
    fun theQueueWaitsAtItsPlaceAlsoAfterASecondPick() {
        play("a b c", at = 1, positionMs = 61_000L)
        preview("x y")
        preview("x y", at = 1)

        assertTrue(behind.isWaiting(player) && behind.playsOnlyPicks(player))
        assertFalse("y still plays", behind.hasEnded(player))
        val kept = behind.take()!!
        assertEquals("a b c", kept.ids())
        assertEquals(1 to 61_000L, kept.index to kept.positionMs)
        assertNull(behind.take())
    }

    /** All that this phone does with its queue when the music moves to another device. */
    @Test
    fun aPauseLeavesTheQueueBehindThePicks() {
        play("a b", at = 1, positionMs = 61_000L)
        preview("x")
        player.playWhenReady = true
        player.playWhenReady = false
        behind.queueChanged(player, cut = false)
        assertTrue(behind.isWaiting(player) && behind.playsOnlyPicks(player))
        assertFalse(behind.hasEnded(player))
        assertEquals("a b", behind.take()!!.ids())
    }

    @Test
    fun droppingTheLastPickEndsThePreviewButClearingTheQueueForgetsIt() {
        play("a b", at = 0)
        preview("x")
        player.clearMediaItems()
        behind.queueChanged(player, cut = true)
        assertTrue(behind.hasEnded(player))

        behind.queueChanged(player, cut = false)
        assertFalse(behind.isWaiting(player))
        assertNull(behind.take())
    }

    @Test
    fun somethingNewerKeepsItsPlace() {
        play("a b", at = 0)
        preview("x")
        play("n", at = 0)
        assertFalse(behind.isWaiting(player))
        assertNull(behind.take())

        preview("x")
        player.addMediaItem(song("added", "Search"))
        behind.queueChanged(player, cut = false)
        assertFalse("a tap would throw the new song away", behind.playsOnlyPicks(player))
        assertEquals("n", behind.take()!!.ids())
    }

    @Test
    fun withoutAQueueBeforeNothingWaits() {
        preview("x")
        preview("x y", at = 1)
        assertFalse(behind.isWaiting(player))
        assertNull(behind.take())
    }

    @Test
    fun aDroppedSongDoesNotComeBackWithTheQueue() {
        play("a b c d", at = 1, positionMs = 5_000L)
        player.shuffleModeEnabled = true
        player.setShuffleOrder(DefaultShuffleOrder(intArrayOf(3, 1, 0, 2), 7))
        preview("x")
        behind.forget("a")
        behind.forget("elsewhere")
        behind.take()!!.let {
            assertEquals("b c d", it.ids())
            assertEquals(0 to 5_000L, it.index to it.positionMs)
            assertEquals(listOf(2, 0, 1), it.order)
        }

        play("a b", at = 1, positionMs = 5_000L)
        preview("b")
        behind.forget("b")
        behind.take()!!.let { assertEquals("a" to 0L, it.ids() to it.positionMs) }
    }
}
