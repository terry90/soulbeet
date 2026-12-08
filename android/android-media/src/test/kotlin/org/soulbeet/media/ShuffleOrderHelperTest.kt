package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import java.lang.reflect.Proxy
import kotlin.random.Random
import org.junit.Assert.assertArrayEquals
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
class ShuffleOrderHelperTest {

    @Test
    fun extractShuffleOrderWalksTimelineAndGuardsEmptyOrCyclicTimelines() {
        val order = intArrayOf(3, 0, 4, 1, 2)
        val player = fakePlayer(count = 5, timeline = TestShuffleTimeline(order))
        assertArrayEquals(order, ShuffleOrderHelper.extractShuffleOrder(player))

        val emptyPlayer = fakePlayer(count = 0, timeline = Timeline.EMPTY)
        assertArrayEquals(IntArray(0), ShuffleOrderHelper.extractShuffleOrder(emptyPlayer))

        val fallbackLinear = fakePlayer(count = 3, timeline = Timeline.EMPTY)
        assertArrayEquals(intArrayOf(0, 1, 2), ShuffleOrderHelper.extractShuffleOrder(fallbackLinear))

        // Cyclic timeline must terminate cleanly and still produce all unique indices 0 until count.
        val cyclicTimeline = object : Timeline() {
            override fun getWindowCount(): Int = 3
            override fun getWindow(windowIndex: Int, window: Window, defaultPositionProjectionUs: Long): Window =
                window.set(
                    windowIndex,
                    null,
                    null,
                    0L,
                    0L,
                    0L,
                    false,
                    false,
                    null,
                    0L,
                    0L,
                    windowIndex,
                    windowIndex,
                    0L,
                )

            override fun getPeriodCount(): Int = 3
            override fun getPeriod(periodIndex: Int, period: Period, setIds: Boolean): Period =
                period.set(periodIndex, periodIndex, periodIndex, 0L, 0L)

            override fun getIndexOfPeriod(uid: Any): Int = uid as? Int ?: C.INDEX_UNSET
            override fun getUidOfPeriod(periodIndex: Int): Any = periodIndex
            override fun getFirstWindowIndex(shuffleModeEnabled: Boolean): Int = 1
            override fun getNextWindowIndex(windowIndex: Int, repeatMode: Int, shuffleModeEnabled: Boolean): Int =
                if (windowIndex == 1) 2 else 1
        }
        val cyclicExtracted = ShuffleOrderHelper.extractShuffleOrder(fakePlayer(count = 3, timeline = cyclicTimeline))
        assertEquals(3, cyclicExtracted.size)
        assertEquals(setOf(0, 1, 2), cyclicExtracted.toSet())
        assertEquals(1, cyclicExtracted[0])
        assertEquals(2, cyclicExtracted[1])
    }

    @Test
    fun buildFreshShuffleOrderPinsCurrentAtZeroKeepsEndlessAtTailAndDiffersFromPrevious() {
        val order = ShuffleOrderHelper.buildFreshShuffleOrder(
            count = 7,
            currentIndex = 2,
            endlessIndices = setOf(5, 6),
            random = Random(42),
        )
        assertEquals(7, order.size)
        assertEquals(setOf(0, 1, 2, 3, 4, 5, 6), order.toSet())
        assertEquals("Current track must be pinned at position 0", 2, order[0])
        assertEquals("Endless tracks must remain at tail", listOf(5, 6), order.slice(5..6))
        assertEquals("Manual others occupy middle slots", setOf(0, 1, 3, 4), order.slice(1..4).toSet())

        // With 2 manual others and a fixed seed that would otherwise reproduce previousOrder,
        // passing previousOrder guarantees a distinct reshuffle.
        val prev = ShuffleOrderHelper.buildFreshShuffleOrder(
            count = 4,
            currentIndex = 0,
            endlessIndices = setOf(3),
            random = Random(7),
        )
        val next = ShuffleOrderHelper.buildFreshShuffleOrder(
            count = 4,
            currentIndex = 0,
            endlessIndices = setOf(3),
            random = Random(7),
            previousOrder = prev,
        )
        assertEquals(0, next[0])
        assertEquals(3, next[3])
        assertFalse("Fresh shuffle must differ from previousOrder when >= 2 manual others", prev.contentEquals(next))
    }

    @Test
    fun insertAfterCurrentShiftsRawIndicesAndSplicesRightAfterCurrent() {
        // Old shuffle order: [2, 0, 3, 1], current is raw 0 (at shuffle pos 1).
        // Insert 2 tracks at raw index 1 (Play Next inserts at curIdx + 1 = 1).
        val oldOrder = intArrayOf(2, 0, 3, 1)
        val updated = ShuffleOrderHelper.insertAfterCurrent(
            oldOrder = oldOrder,
            insertRawIndex = 1,
            insertCount = 2,
            currentRawIndex = 0,
        )
        // Existing >= 1 shift by +2: 2->4, 0->0, 3->5, 1->3.
        // Inserted raw indices [1, 2] splice immediately after current (raw 0 at pos 1).
        assertArrayEquals(intArrayOf(4, 0, 1, 2, 5, 3), updated)
    }

    @Test
    fun insertBeforeEndlessShiftsRawIndicesAndRespectsEndlessBoundary() {
        // Old shuffle order: [3, 0, 2, 4, 5, 1]
        // Current is raw 0 (pos 1); raw 2 is manual; raw 4, 5, 1 are Endless.
        // Insert 2 manual tracks at raw index 4 (linear boundary before Endless).
        val oldOrder = intArrayOf(3, 0, 2, 4, 5, 1)
        // After inserting 2 items at raw 4:
        // Existing >= 4 shift by +2: 3->3, 0->0, 2->2, 4->6, 5->7, 1->1.
        // Shifted order before splice: [3, 0, 2, 6, 7, 1], where Endless are {6, 7, 1}.
        val endlessAfterInsert = setOf(6, 7, 1)
        val updated = ShuffleOrderHelper.insertBeforeEndless(
            oldOrder = oldOrder,
            insertRawIndex = 4,
            insertCount = 2,
            currentRawIndex = 0,
            isEndlessAtNewRaw = { it in endlessAfterInsert },
        )
        // Must splice [4, 5] right before first upcoming Endless (raw 6 at pos 3).
        assertArrayEquals(intArrayOf(3, 0, 2, 4, 5, 6, 7, 1), updated)

        // When no upcoming Endless items exist, appends at the tail.
        val noEndless = ShuffleOrderHelper.insertBeforeEndless(
            oldOrder = intArrayOf(2, 0, 1),
            insertRawIndex = 3,
            insertCount = 1,
            currentRawIndex = 0,
            isEndlessAtNewRaw = { false },
        )
        assertArrayEquals(intArrayOf(2, 0, 1, 3), noEndless)
    }

    @Test
    fun appendAtTailShiftsIfNeededAndAppendsAtEnd() {
        val oldOrder = intArrayOf(2, 0, 1)
        assertArrayEquals(
            intArrayOf(2, 0, 1, 3, 4),
            ShuffleOrderHelper.appendAtTail(oldOrder, insertRawIndex = 3, insertCount = 2),
        )
        assertArrayEquals(
            intArrayOf(4, 0, 3, 1, 2),
            ShuffleOrderHelper.appendAtTail(oldOrder, insertRawIndex = 1, insertCount = 2),
        )
    }

    @Test
    fun moveInShuffleOrderMovesWithoutAlteringRawIndices() {
        val oldOrder = intArrayOf(3, 0, 2, 1, 4)
        assertArrayEquals(
            intArrayOf(3, 2, 1, 0, 4),
            ShuffleOrderHelper.moveInShuffleOrder(oldOrder, fromShufflePos = 1, toShufflePos = 3),
        )
        assertArrayEquals(
            intArrayOf(3, 4, 0, 2, 1),
            ShuffleOrderHelper.moveInShuffleOrder(oldOrder, fromShufflePos = 4, toShufflePos = 1),
        )
        // Out-of-bounds or no-op returns an unchanged copy.
        assertArrayEquals(
            oldOrder,
            ShuffleOrderHelper.moveInShuffleOrder(oldOrder, fromShufflePos = -1, toShufflePos = 2),
        )
    }

    @Test
    fun promoteEndlessInShuffleOrderMovesPromotedTrackBeforeFirstUpcomingEndless() {
        // Order: [0(played), 2(current), 1(manual), 4(endless), 5(endless), 3(promoted from endless)]
        val oldOrder = intArrayOf(0, 2, 1, 4, 5, 3)
        val endlessRaw = setOf(4, 5) // 3 already had its endless flag cleared
        val updated = ShuffleOrderHelper.promoteEndlessInShuffleOrder(
            oldOrder = oldOrder,
            rawIndex = 3,
            currentRawIndex = 2,
            isEndlessAtRaw = { it in endlessRaw },
        )
        // 3 moves right before first upcoming endless (raw 4 at pos 3).
        assertArrayEquals(intArrayOf(0, 2, 1, 3, 4, 5), updated)

        // If already before all upcoming endless items, order does not change.
        val alreadyFirst = ShuffleOrderHelper.promoteEndlessInShuffleOrder(
            oldOrder = intArrayOf(0, 2, 1, 3, 4, 5),
            rawIndex = 3,
            currentRawIndex = 2,
            isEndlessAtRaw = { it in endlessRaw },
        )
        assertArrayEquals(intArrayOf(0, 2, 1, 3, 4, 5), alreadyFirst)
    }

    @Test
    fun replaceUpcomingInShuffleOrderPreservesPlayedHistoryAndCurrentAndAppendsNewItems() {
        // Shuffle order: [3(played), 0(played), 2(current), 1(unplayed), 4(unplayed)]
        val oldOrder = intArrayOf(3, 0, 2, 1, 4)
        val upcomingToRemove = ShuffleOrderHelper.collectUpcomingIndicesDescending(oldOrder, currentRawIndex = 2)
        assertEquals(listOf(4, 1), upcomingToRemove)

        // After removing raw 4 and raw 1:
        // raw 0 -> 0, raw 2 -> 1, raw 3 -> 2 (3 remaining items, so newItemsRawStart = 3).
        val newOrder = ShuffleOrderHelper.replaceUpcomingInShuffleOrder(
            oldOrder = oldOrder,
            currentRawIndex = 2,
            newItemsRawStart = 3,
            newItemsCount = 2,
        )
        assertArrayEquals(intArrayOf(2, 0, 1, 3, 4), newOrder)
        assertTrue(newOrder.toSet() == setOf(0, 1, 2, 3, 4))
    }

    @Test
    fun evaluatePendingPinnedShuffleGuardsGenerationReasonAndExpectedCount() {
        assertEquals(
            PendingPinnedShuffleDecision.NONE,
            evaluatePendingPinnedShuffle(
                pending = null,
                currentGeneration = 1L,
                timelineChangeReason = Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED,
                currentMediaItemCount = 5,
            ),
        )

        val pending = PendingPinnedShuffle(generation = 4L, startIndex = 2, expectedItemCount = 10)

        // Stale generation clears immediately
        assertEquals(
            PendingPinnedShuffleDecision.CLEAR_STALE,
            evaluatePendingPinnedShuffle(
                pending = pending,
                currentGeneration = 5L,
                timelineChangeReason = Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED,
                currentMediaItemCount = 10,
            ),
        )

        // SOURCE_UPDATE (metadata/duration update) must NOT prematurely consume pending pin
        assertEquals(
            PendingPinnedShuffleDecision.DEFER,
            evaluatePendingPinnedShuffle(
                pending = pending,
                currentGeneration = 4L,
                timelineChangeReason = Player.TIMELINE_CHANGE_REASON_SOURCE_UPDATE,
                currentMediaItemCount = 10,
            ),
        )

        // Wrong mediaItemCount (old playlist before setMediaItems lands) must NOT consume
        assertEquals(
            PendingPinnedShuffleDecision.DEFER,
            evaluatePendingPinnedShuffle(
                pending = pending,
                currentGeneration = 4L,
                timelineChangeReason = Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED,
                currentMediaItemCount = 3,
            ),
        )

        // Exact generation + PLAYLIST_CHANGED + expectedItemCount applies and consumes
        assertEquals(
            PendingPinnedShuffleDecision.APPLY,
            evaluatePendingPinnedShuffle(
                pending = pending,
                currentGeneration = 4L,
                timelineChangeReason = Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED,
                currentMediaItemCount = 10,
            ),
        )
    }

    @Test
    fun deduplicateUpcomingItemsRemovesActiveTrackAndDuplicatesPreservingOrder() {
        fun item(id: String): MediaItem = MediaItem.Builder().setMediaId(id).build()
        val input = listOf(item("a"), item("b"), item("c"), item("b"), item("a"), item("d"))

        val filtered = deduplicateUpcomingItems(input, activeTrackId = "a")
        assertEquals(listOf("b", "c", "d"), filtered.map { it.mediaId })

        val allActive = deduplicateUpcomingItems(listOf(item("a"), item("a")), activeTrackId = "a")
        assertTrue(allActive.isEmpty())

        val noActive = deduplicateUpcomingItems(listOf(item("x"), item("y"), item("x")), activeTrackId = null)
        assertEquals(listOf("x", "y"), noActive.map { it.mediaId })
    }

    private fun fakePlayer(count: Int, timeline: Timeline): Player = Proxy.newProxyInstance(
        Player::class.java.classLoader,
        arrayOf(Player::class.java),
    ) { _, method, _ ->
        when (method.name) {
            "getMediaItemCount" -> count
            "getCurrentTimeline" -> timeline
            else -> throw UnsupportedOperationException("Unexpected Player call: ${method.name}")
        }
    } as Player

    private class TestShuffleTimeline(private val order: IntArray) : Timeline() {
        override fun getWindowCount(): Int = order.size

        override fun getWindow(windowIndex: Int, window: Window, defaultPositionProjectionUs: Long): Window =
            window.set(
                windowIndex,
                null,
                null,
                0L,
                0L,
                0L,
                false,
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

        override fun getIndexOfPeriod(uid: Any): Int = uid as? Int ?: C.INDEX_UNSET

        override fun getUidOfPeriod(periodIndex: Int): Any = periodIndex

        override fun getFirstWindowIndex(shuffleModeEnabled: Boolean): Int =
            if (order.isEmpty()) C.INDEX_UNSET else if (shuffleModeEnabled) order[0] else 0

        override fun getNextWindowIndex(windowIndex: Int, repeatMode: Int, shuffleModeEnabled: Boolean): Int {
            if (!shuffleModeEnabled) {
                return if (windowIndex + 1 < order.size) windowIndex + 1 else C.INDEX_UNSET
            }
            val pos = order.indexOf(windowIndex)
            return if (pos < 0 || pos + 1 >= order.size) C.INDEX_UNSET else order[pos + 1]
        }
    }
}
