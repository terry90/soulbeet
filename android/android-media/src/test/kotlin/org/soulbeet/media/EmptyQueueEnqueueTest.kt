package org.soulbeet.media

import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.lang.reflect.Proxy

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class EmptyQueueEnqueueTest {

    private fun albumTracks(count: Int, prefix: String = "album"): List<MediaItem> =
        (1..count).map { idx ->
            AutoBrowseTree.mapTrack(
                track = FakeCoreClient.sampleTrack("$prefix-$idx", title = "Track $idx"),
                artAuthority = "org.soulbeet.art",
                isEndless = false,
            )
        }

    @Test
    fun enqueueNextOnEmptyQueueDisablesPlayWhenReadyBeforePrepareAndPreservesSequentialOrderUnderShuffle() {
        val state = FakeQueuePlayerState(
            playWhenReady = true,
            shuffleModeEnabled = true,
        )
        val player = state.asPlayer()
        val album = albumTracks(5)
        var appliedShuffleOrder: IntArray? = null

        enqueueNextOnPlayer(player, album) { order ->
            appliedShuffleOrder = order
            state.shuffleOrder = order
            state.callLog.add("applyShuffleOrder")
        }

        assertFalse("playWhenReady must be false so empty-queue enqueue never auto-starts", state.playWhenReady)
        assertTrue("prepare() must be called on empty queue", state.prepareCount == 1)
        assertEquals(
            album.map { AutoBrowseTree.resolveTrackId(it) },
            state.queue.map { AutoBrowseTree.resolveTrackId(it) },
        )
        assertNotNull("Sequential shuffle order must be applied when shuffleModeEnabled is true", appliedShuffleOrder)
        assertArrayEquals(intArrayOf(0, 1, 2, 3, 4), appliedShuffleOrder)

        val setPlayWhenReadyIdx = state.callLog.indexOf("setPlayWhenReady(false)")
        val prepareIdx = state.callLog.indexOf("prepare")
        assertTrue(
            "setPlayWhenReady(false) must run before prepare(); log=${state.callLog}",
            setPlayWhenReadyIdx in 0 until prepareIdx,
        )
    }

    @Test
    fun enqueueLastOnEmptyQueueDisablesPlayWhenReadyBeforePrepareAndPreservesSequentialOrderUnderShuffle() {
        val state = FakeQueuePlayerState(
            playWhenReady = true,
            shuffleModeEnabled = true,
        )
        val player = state.asPlayer()
        val album = albumTracks(6)
        var appliedShuffleOrder: IntArray? = null

        enqueueLastOnPlayer(player, album) { order ->
            appliedShuffleOrder = order
            state.shuffleOrder = order
            state.callLog.add("applyShuffleOrder")
        }

        assertFalse("playWhenReady must be false so empty-queue enqueue never auto-starts", state.playWhenReady)
        assertEquals(1, state.prepareCount)
        assertEquals(
            album.map { AutoBrowseTree.resolveTrackId(it) },
            state.queue.map { AutoBrowseTree.resolveTrackId(it) },
        )
        assertNotNull(appliedShuffleOrder)
        assertArrayEquals(intArrayOf(0, 1, 2, 3, 4, 5), appliedShuffleOrder)

        val setPlayWhenReadyIdx = state.callLog.indexOf("setPlayWhenReady(false)")
        val prepareIdx = state.callLog.indexOf("prepare")
        assertTrue(
            "setPlayWhenReady(false) must run before prepare(); log=${state.callLog}",
            setPlayWhenReadyIdx in 0 until prepareIdx,
        )
    }

    @Test
    fun enqueueOnEmptyQueueWithoutShuffleDoesNotApplyCustomShuffleOrder() {
        val stateNext = FakeQueuePlayerState(playWhenReady = true, shuffleModeEnabled = false)
        var nextShuffleApplied: IntArray? = null
        enqueueNextOnPlayer(stateNext.asPlayer(), albumTracks(3)) { nextShuffleApplied = it }
        assertFalse(stateNext.playWhenReady)
        assertEquals(1, stateNext.prepareCount)
        assertNull(nextShuffleApplied)

        val stateLast = FakeQueuePlayerState(playWhenReady = true, shuffleModeEnabled = false)
        var lastShuffleApplied: IntArray? = null
        enqueueLastOnPlayer(stateLast.asPlayer(), albumTracks(3)) { lastShuffleApplied = it }
        assertFalse(stateLast.playWhenReady)
        assertEquals(1, stateLast.prepareCount)
        assertNull(lastShuffleApplied)
    }

    @Test
    fun enqueueOnNonEmptyPlayingQueueNeverInterruptsPlaybackAndPreservesOrder() {
        val existing = mutableListOf(
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("cur"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("manual-2"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("endless-1"), "org.soulbeet.art", isEndless = true),
        )
        val state = FakeQueuePlayerState(
            queue = existing,
            currentIndex = 0,
            playWhenReady = true,
            shuffleModeEnabled = true,
            shuffleOrder = intArrayOf(0, 1, 2),
        )
        val player = state.asPlayer()
        val nextBatch = albumTracks(2, prefix = "next")
        enqueueNextOnPlayer(player, nextBatch) { order -> state.shuffleOrder = order }

        assertTrue("Active playback must never be paused by enqueueNext", state.playWhenReady)
        assertEquals(0, state.prepareCount)
        assertEquals(
            listOf("cur", "next-1", "next-2", "manual-2", "endless-1"),
            state.queue.map { AutoBrowseTree.resolveTrackId(it) },
        )
        assertArrayEquals(intArrayOf(0, 1, 2, 3, 4), state.shuffleOrder)

        val lastBatch = albumTracks(2, prefix = "last")
        enqueueLastOnPlayer(player, lastBatch) { order -> state.shuffleOrder = order }

        assertTrue("Active playback must never be paused by enqueueLast", state.playWhenReady)
        assertEquals(
            listOf("cur", "next-1", "next-2", "manual-2", "last-1", "last-2", "endless-1"),
            state.queue.map { AutoBrowseTree.resolveTrackId(it) },
        )
        assertArrayEquals(intArrayOf(0, 1, 2, 3, 4, 5, 6), state.shuffleOrder)
    }

    @Test
    fun enqueueNextOnEndedNonEmptyQueueDisablesPlayWhenReadyBeforeAddMediaItems() {
        val existing = mutableListOf(
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("ended-1"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("ended-2"), "org.soulbeet.art", isEndless = false),
        )
        val state = FakeQueuePlayerState(
            queue = existing,
            currentIndex = 1,
            playWhenReady = true,
            playbackState = Player.STATE_ENDED,
            shuffleModeEnabled = false,
        )
        val player = state.asPlayer()
        val added = albumTracks(2, prefix = "shared")

        enqueueNextOnPlayer(player, added) { order -> state.shuffleOrder = order }

        assertFalse("playWhenReady must be false when enqueueNext runs on STATE_ENDED queue", state.playWhenReady)
        assertEquals(0, state.prepareCount)
        assertEquals(
            listOf("ended-1", "ended-2", "shared-1", "shared-2"),
            state.queue.map { AutoBrowseTree.resolveTrackId(it) },
        )
        val disableIdx = state.callLog.indexOf("setPlayWhenReady(false)")
        val addIdx = state.callLog.indexOfFirst { it.startsWith("addMediaItems(") }
        assertTrue(
            "setPlayWhenReady(false) must run before addMediaItems(); log=${state.callLog}",
            disableIdx in 0 until addIdx,
        )
    }

    @Test
    fun enqueueLastOnEndedNonEmptyQueueDisablesPlayWhenReadyBeforeAddMediaItems() {
        val existing = mutableListOf(
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("ended-1"), "org.soulbeet.art", isEndless = false),
        )
        val state = FakeQueuePlayerState(
            queue = existing,
            currentIndex = 0,
            playWhenReady = true,
            playbackState = Player.STATE_ENDED,
            shuffleModeEnabled = false,
        )
        val player = state.asPlayer()
        val added = albumTracks(2, prefix = "shared")

        enqueueLastOnPlayer(player, added) { order -> state.shuffleOrder = order }

        assertFalse("playWhenReady must be false when enqueueLast runs on STATE_ENDED queue", state.playWhenReady)
        assertEquals(0, state.prepareCount)
        assertEquals(
            listOf("ended-1", "shared-1", "shared-2"),
            state.queue.map { AutoBrowseTree.resolveTrackId(it) },
        )
        val disableIdx = state.callLog.indexOf("setPlayWhenReady(false)")
        val addIdx = state.callLog.indexOfFirst { it.startsWith("addMediaItems(") }
        assertTrue(
            "setPlayWhenReady(false) must run before addMediaItems(); log=${state.callLog}",
            disableIdx in 0 until addIdx,
        )
    }

    private class FakeQueuePlayerState(
        val queue: MutableList<MediaItem> = mutableListOf(),
        var currentIndex: Int = 0,
        var playWhenReady: Boolean = false,
        var playbackState: Int = Player.STATE_READY,
        var shuffleModeEnabled: Boolean = false,
        var shuffleOrder: IntArray = IntArray(0),
    ) {
        var prepareCount: Int = 0
        val callLog: MutableList<String> = mutableListOf()

        fun asPlayer(): Player = Proxy.newProxyInstance(
            Player::class.java.classLoader,
            arrayOf(Player::class.java),
        ) { _, method, args ->
            when (method.name) {
                "getMediaItemCount" -> queue.size
                "getCurrentMediaItemIndex" -> if (queue.isEmpty()) C.INDEX_UNSET else currentIndex
                "getMediaItemAt" -> queue[args!![0] as Int]
                "getPlayWhenReady" -> playWhenReady
                "getPlaybackState" -> playbackState
                "setPlayWhenReady" -> {
                    val value = args!![0] as Boolean
                    playWhenReady = value
                    callLog.add("setPlayWhenReady($value)")
                    Unit
                }
                "getShuffleModeEnabled" -> shuffleModeEnabled
                "getCurrentTimeline" -> OrderTimeline(
                    if (shuffleOrder.size == queue.size) shuffleOrder else IntArray(queue.size) { it },
                )
                "setMediaItems" -> {
                    @Suppress("UNCHECKED_CAST")
                    val items = args!![0] as List<MediaItem>
                    val startIdx = if (args.size >= 2 && args[1] is Int) args[1] as Int else 0
                    queue.clear()
                    queue.addAll(items)
                    currentIndex = startIdx
                    shuffleOrder = IntArray(queue.size) { it }
                    callLog.add("setMediaItems(${items.size})")
                    Unit
                }
                "addMediaItems" -> {
                    if (args!!.size == 2 && args[0] is Int) {
                        val idx = args[0] as Int
                        @Suppress("UNCHECKED_CAST")
                        val items = args[1] as List<MediaItem>
                        queue.addAll(idx, items)
                        callLog.add("addMediaItems($idx,${items.size})")
                    } else {
                        @Suppress("UNCHECKED_CAST")
                        val items = args[0] as List<MediaItem>
                        queue.addAll(items)
                        callLog.add("addMediaItems(${items.size})")
                    }
                    Unit
                }
                "prepare" -> {
                    prepareCount++
                    callLog.add("prepare")
                    Unit
                }
                else -> throw UnsupportedOperationException("Unexpected Player call: ${method.name}")
            }
        } as Player
    }

    private class OrderTimeline(
        private val order: IntArray,
    ) : Timeline() {
        override fun getWindowCount(): Int = order.size

        override fun getWindow(
            windowIndex: Int,
            window: Window,
            defaultPositionProjectionUs: Long,
        ): Window = window.set(
            windowIndex,
            MediaItem.EMPTY,
            null,
            0L,
            0L,
            0L,
            true,
            false,
            null,
            0L,
            0L,
            windowIndex,
            windowIndex,
            0L,
        )

        override fun getPeriodCount(): Int = order.size

        override fun getPeriod(periodIndex: Int, period: Period, setIds: Boolean): Period =
            period.set(periodIndex, periodIndex, periodIndex, 0L, 0L)

        override fun getIndexOfPeriod(uid: Any): Int = (uid as? Int) ?: C.INDEX_UNSET

        override fun getUidOfPeriod(periodIndex: Int): Any = periodIndex

        override fun getFirstWindowIndex(shuffleModeEnabled: Boolean): Int =
            if (order.isEmpty()) C.INDEX_UNSET else if (shuffleModeEnabled) order[0] else 0

        override fun getNextWindowIndex(
            windowIndex: Int,
            repeatMode: Int,
            shuffleModeEnabled: Boolean,
        ): Int {
            if (!shuffleModeEnabled) {
                return if (windowIndex + 1 < order.size) windowIndex + 1 else C.INDEX_UNSET
            }
            val pos = order.indexOf(windowIndex)
            return if (pos in 0 until order.lastIndex) order[pos + 1] else C.INDEX_UNSET
        }
    }
}
