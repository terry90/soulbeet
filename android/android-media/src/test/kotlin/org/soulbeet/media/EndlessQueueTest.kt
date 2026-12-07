package org.soulbeet.media

import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import java.lang.reflect.Proxy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.soulbeet.core.FfiEndlessFeel

@RunWith(RobolectricTestRunner::class)
class EndlessQueueTest {

    @Test
    fun earlySkipDetectionRespectsThresholdAndReason() {
        // 30% of 200s = 60s, capped at 30s -> skip at 29s counts as early skip
        assertTrue(
            EndlessQueueHelper.isEarlySkip(
                transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_SEEK,
                prevPositionMs = 29_000L,
                prevDurationMs = 200_000L,
            ),
        )
        // Skip at 35s is past 30s cap -> not early skip
        assertFalse(
            EndlessQueueHelper.isEarlySkip(
                transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_SEEK,
                prevPositionMs = 35_000L,
                prevDurationMs = 200_000L,
            ),
        )
        // 30% of 40s = 12s -> skip at 11s is early, 13s is not
        assertTrue(
            EndlessQueueHelper.isEarlySkip(
                transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_SEEK,
                prevPositionMs = 11_000L,
                prevDurationMs = 40_000L,
            ),
        )
        assertFalse(
            EndlessQueueHelper.isEarlySkip(
                transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_SEEK,
                prevPositionMs = 13_000L,
                prevDurationMs = 40_000L,
            ),
        )
        // Track shorter than or equal to 5s never counts as early skip
        assertFalse(
            EndlessQueueHelper.isEarlySkip(
                transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_SEEK,
                prevPositionMs = 1_000L,
                prevDurationMs = 5_000L,
            ),
        )
        // Natural completion (AUTO) never counts as early skip
        assertFalse(
            EndlessQueueHelper.isEarlySkip(
                transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_AUTO,
                prevPositionMs = 1_000L,
                prevDurationMs = 200_000L,
            ),
        )
    }

    @Test
    fun boundedTrackingRespectsCapsAndDeduplicates() {
        val recent = ArrayDeque<String>()
        for (i in 1..15) {
            EndlessQueueHelper.recordBoundedRecent(recent, "track-$i")
        }
        assertEquals(EndlessQueueHelper.MAX_RECENT_IDS, recent.size)
        assertEquals("track-15", recent.first())
        assertEquals("track-6", recent.last())

        // Re-recording an existing track moves it to front without duplicating
        EndlessQueueHelper.recordBoundedRecent(recent, "track-8")
        assertEquals(EndlessQueueHelper.MAX_RECENT_IDS, recent.size)
        assertEquals("track-8", recent.first())

        val history = LinkedHashSet<String>()
        for (i in 1..120) {
            EndlessQueueHelper.recordBoundedHistory(history, "h-$i")
        }
        assertEquals(EndlessQueueHelper.MAX_SESSION_HISTORY, history.size)
        assertFalse(history.contains("h-1"))
        assertTrue(history.contains("h-120"))
    }

    @Test
    fun endlessExtrasAndPromotionRoundTrip() {
        val track = FakeCoreClient.sampleTrack("t-endless")
        val item = AutoBrowseTree.mapTrack(
            track = track,
            artAuthority = "org.soulbeet.art",
            isEndless = true,
            reasonLabel = "Sonic match",
        )
        assertTrue(AutoBrowseTree.isEndlessFromExtras(item.mediaMetadata.extras))
        assertEquals("Sonic match", AutoBrowseTree.reasonLabelFromExtras(item.mediaMetadata.extras))

        val promoted = AutoBrowseTree.withEndlessFlag(item, isEndless = false, reasonLabel = null)
        assertFalse(AutoBrowseTree.isEndlessFromExtras(promoted.mediaMetadata.extras))
        assertNull(AutoBrowseTree.reasonLabelFromExtras(promoted.mediaMetadata.extras))
        assertEquals("t-endless", AutoBrowseTree.resolveTrackId(promoted))
    }

    @Test
    fun endlessFeelParsingAndBackoffCapsCleanly() {
        assertEquals(FfiEndlessFeel.TIGHT, parseEndlessFeel("tight"))
        assertEquals(FfiEndlessFeel.ADVENTUROUS, parseEndlessFeel("ADVENTUROUS"))
        assertEquals(FfiEndlessFeel.BALANCED, parseEndlessFeel("unknown"))
        assertEquals("balanced", endlessFeelToKey(FfiEndlessFeel.BALANCED))

        assertEquals(0L, EndlessQueueHelper.computeBackoffMs(0))
        assertEquals(5_000L, EndlessQueueHelper.computeBackoffMs(1))
        assertEquals(10_000L, EndlessQueueHelper.computeBackoffMs(2))
        assertEquals(60_000L, EndlessQueueHelper.computeBackoffMs(10))
    }

    @Test
    fun collectUnplayedEndlessIndicesRespectsShuffleOrder() {
        val items = listOf(
            // 0: Endless (already played in shuffle order)
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("e0"), "org.soulbeet.art", isEndless = true),
            // 1: Endless (upcoming in shuffle order, raw index < current)
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("e1"), "org.soulbeet.art", isEndless = true),
            // 2: Manual (currently playing)
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("m2"), "org.soulbeet.art", isEndless = false),
            // 3: Endless (upcoming in shuffle order, raw index > current)
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("e3"), "org.soulbeet.art", isEndless = true),
            // 4: Manual (upcoming in shuffle order)
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("m4"), "org.soulbeet.art", isEndless = false),
            // 5: Endless (already played in shuffle order, raw index > current)
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("e5"), "org.soulbeet.art", isEndless = true),
        )
        // Active shuffle order: 5 -> 0 -> [2 current] -> 1 -> 4 -> 3
        val shuffleOrder = intArrayOf(5, 0, 2, 1, 4, 3)

        val shuffledPlayer = fakePlayer(
            items = items,
            currentIndex = 2,
            shuffleEnabled = true,
            timeline = ShuffledOrderTimeline(shuffleOrder),
        )
        // Only upcoming shuffled Endless indices (1 and 3) are selected, sorted descending;
        // index 5 (already played) and index 4 (manual) must NOT be included.
        assertEquals(
            listOf(3, 1),
            EndlessQueueHelper.collectUnplayedEndlessIndicesDescending(shuffledPlayer),
        )

        val linearPlayer = fakePlayer(
            items = items,
            currentIndex = 2,
            shuffleEnabled = false,
            timeline = ShuffledOrderTimeline(shuffleOrder),
        )
        // In linear mode, only Endless items at raw indices > 2 (3 and 5) are selected, descending.
        assertEquals(
            listOf(5, 3),
            EndlessQueueHelper.collectUnplayedEndlessIndicesDescending(linearPlayer),
        )
    }

    private fun fakePlayer(
        items: List<MediaItem>,
        currentIndex: Int,
        shuffleEnabled: Boolean,
        timeline: Timeline,
    ): Player = Proxy.newProxyInstance(
        Player::class.java.classLoader,
        arrayOf(Player::class.java),
    ) { _, method, args ->
        when (method.name) {
            "getMediaItemCount" -> items.size
            "getCurrentMediaItemIndex" -> currentIndex
            "getShuffleModeEnabled" -> shuffleEnabled
            "getCurrentTimeline" -> timeline
            "getMediaItemAt" -> items[(args!![0] as Int)]
            else -> throw UnsupportedOperationException("Unexpected Player call: ${method.name}")
        }
    } as Player

    private class ShuffledOrderTimeline(
        private val shuffleOrder: IntArray,
    ) : Timeline() {
        override fun getWindowCount(): Int = shuffleOrder.size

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

        override fun getPeriodCount(): Int = shuffleOrder.size

        override fun getPeriod(periodIndex: Int, period: Period, setIds: Boolean): Period =
            period.set(periodIndex, periodIndex, periodIndex, 0L, 0L)

        override fun getIndexOfPeriod(uid: Any): Int = (uid as? Int) ?: C.INDEX_UNSET

        override fun getUidOfPeriod(periodIndex: Int): Any = periodIndex

        override fun getNextWindowIndex(
            windowIndex: Int,
            repeatMode: Int,
            shuffleModeEnabled: Boolean,
        ): Int {
            if (!shuffleModeEnabled) {
                return if (windowIndex + 1 < shuffleOrder.size) windowIndex + 1 else C.INDEX_UNSET
            }
            val pos = shuffleOrder.indexOf(windowIndex)
            return if (pos in 0 until shuffleOrder.lastIndex) shuffleOrder[pos + 1] else C.INDEX_UNSET
        }
    }
}
