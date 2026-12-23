package org.soulbeet.media

import android.content.Context
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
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
class QueueCutTest {
    private val player = ExoPlayer.Builder(ApplicationProvider.getApplicationContext<Context>()).build()

    @After
    fun release() = player.release()

    /** `~` marks a generated song. */
    private fun song(word: String): MediaItem {
        val item = MediaItem.Builder().setMediaId(word).setUri("file:///example/${word.drop(1)}.mp3").build()
        return if (word.startsWith("~")) AutoBrowseTree.withEndlessFlag(item, true, null) else item
    }

    /** `*` marks the current song. */
    private fun play(queue: String, order: IntArray? = null) {
        val words = queue.split(' ')
        player.setMediaItems(words.map { song(it.removeSuffix("*")) }, words.indexOfFirst { it.endsWith('*') }, 42_000L)
        if (order != null) {
            player.shuffleModeEnabled = true
            shuffle(order)
        }
        player.playWhenReady = true
    }

    private fun shuffle(order: IntArray) = player.setShuffleOrder(DefaultShuffleOrder(order, 7))

    private fun words(indices: Iterable<Int>) = indices.joinToString(" ") {
        player.getMediaItemAt(it).mediaId + if (it == player.currentMediaItemIndex) "*" else ""
    }

    private fun queue() = words(0 until player.mediaItemCount)

    private fun turns() = words(ShuffleOrderHelper.extractShuffleOrder(player).asIterable())

    private fun cut(pick: QueuePick): QueueCut = QueueCutter.cut(player, QueueCutter.indicesOf(player, pick))!!

    private fun remove(id: String) =
        cut(QueuePick.Entry((0 until player.mediaItemCount).first { player.getMediaItemAt(it).mediaId == id }, id))

    private fun restore(cut: QueueCut, keepEndless: Boolean = true, sameShuffle: Boolean = true) =
        QueueCutter.restore(player, cut, keepEndless, sameShuffle, ::shuffle)

    @Test
    fun aSongReturnsToItsSlotAndTheCurrentOneIsNotTouched() {
        play("a b* c d")
        val cut = remove("c")
        assertEquals("a b* d", queue())
        assertTrue(restore(cut))
        assertEquals("a b* c d", queue())
        assertEquals(42_000L, player.currentPosition)
        assertTrue(player.playWhenReady)
    }

    @Test
    fun anEntryThatIsNoLongerThereIsNotTaken() {
        play("a* b c")
        assertEquals(emptyList<Int>(), QueueCutter.indicesOf(player, QueuePick.Entry(1, "c")))
        assertEquals(emptyList<Int>(), QueueCutter.indicesOf(player, QueuePick.Entry(9, "c")))
        assertNull(QueueCutter.cut(player, emptyList()))
    }

    @Test
    fun oneOfTwoCopiesReturnsToItsOwnPlace() {
        play("a* b c b d")
        val cut = cut(QueuePick.Entry(3, "b"))
        player.moveMediaItem(1, 3)
        assertEquals("a* c d b", queue())
        restore(cut)
        assertEquals("a* c b d b", queue())
    }

    @Test
    fun placesFollowTheSongsAroundThemWhenTheQueueChanged() {
        play("a* b c d e")
        val cut = remove("d")
        player.addMediaItem(1, song("x"))
        player.removeMediaItem(2)
        player.moveMediaItem(0, 3)
        restore(cut)
        assertEquals("x c d e a*", queue())
    }

    @Test
    fun whatWasAskedToPlayNextKeepsItsTurn() {
        play("a* b c")
        val cut = remove("b")
        player.addMediaItem(1, song("x"))
        restore(cut)
        assertEquals("a* x b c", queue())
    }

    @Test
    fun shuffledSongsKeepTheirSlotAndTheirTurn() {
        play("a* b c d e", intArrayOf(0, 3, 1, 4, 2))
        assertEquals("a* d b e c", turns())
        val first = remove("b")
        val second = remove("d")
        assertEquals("a* e c", turns())
        restore(second)
        restore(first)
        assertEquals("a* b c d e", queue())
        assertEquals("a* d b e c", turns())
    }

    @Test
    fun afterANewShuffleTheSongsComeAfterTheOtherChosenOnes() {
        play("a* b c d ~e", intArrayOf(0, 3, 1, 2, 4))
        val cut = remove("c")
        shuffle(intArrayOf(0, 1, 2, 3))
        restore(cut, sameShuffle = false)
        assertEquals("a* b c d ~e", queue())
        assertEquals("a* b d c ~e", turns())
    }

    @Test
    fun clearingUpNextKeepsTheCurrentSongAndTheEarlierOnes() {
        play("a b* c d ~e")
        val cut = cut(QueuePick.UpNext)
        assertEquals("a b*", queue())
        assertTrue(player.playWhenReady)
        restore(cut)
        assertEquals("a b* c d ~e", queue())

        play("a b c* d e", intArrayOf(1, 2, 4, 0, 3))
        val shuffled = cut(QueuePick.UpNext)
        assertEquals("b c*", queue())
        restore(shuffled)
        assertEquals("a b c* d e", queue())
        assertEquals("b c* e a d", turns())
    }

    @Test
    fun generatedSongsStayAwayWhenTheirStyleChanged() {
        play("a* b ~c")
        val cut = cut(QueuePick.UpNext)
        assertTrue(restore(cut, keepEndless = false))
        assertEquals("a* b", queue())
        val generated = QueueCut(cut.songs.filter { it.isEndless }, cut.linear, cut.playback)
        assertFalse(restore(generated, keepEndless = false))
    }

    @Test
    fun removingTheCurrentSongPlaysTheNextAndUndoDoesNotRestartIt() {
        play("a b* c")
        val cut = remove("b")
        assertEquals("a c*", queue())
        assertTrue(player.playWhenReady)
        restore(cut)
        assertEquals("a b c*", queue())
        assertTrue(player.playWhenReady)
    }

    @Test
    fun theOnlySongReturnsPaused() {
        play("a*")
        val cut = remove("a")
        assertEquals(0, player.mediaItemCount)
        assertFalse(player.playWhenReady)
        restore(cut)
        assertEquals("a*", queue())
        assertFalse(player.playWhenReady)
    }

    @Test
    fun allCopiesLeaveTogetherAndTheNextOtherSongPlays() {
        play("a b* b c b")
        val cut = cut(QueuePick.Copies("b"))
        assertEquals("a c*", queue())
        restore(cut)
        assertEquals("a b b c* b", queue())
    }

    @Test
    fun aLongQueueIsMatchedAroundAMovedSong() {
        val old = (0 until 5_000).toList()
        val now = old.toMutableList().apply { add(4_000, removeAt(10)) }
        val places = QueueCutter.places(old, now, listOf(0, 11, 4_500), C.INDEX_UNSET) { false }
        assertEquals(listOf(0, 10, 4_500), places)
    }
}
