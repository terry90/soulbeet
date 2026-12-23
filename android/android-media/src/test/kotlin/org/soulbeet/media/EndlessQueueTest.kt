package org.soulbeet.media

import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import java.lang.reflect.Proxy
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessTrack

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
    fun shuffledRecoveryAndGeneratedOccurrencesSurviveRestart() = runTest {
        val core = FakeCoreClient()
        val ids = listOf("a", "b", "c", "a")
        val order = listOf(2, 0, 1, 3)
        ids.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        val items = ids.mapIndexed { raw, id ->
            AutoBrowseTree.mapTrack(core.tracksById.getValue(id), "org.soulbeet.art", isEndless = raw == 3)
        }
        val before = fakePlayer(items, 2, true, ShuffledOrderTimeline(order.toIntArray()))
        assertEquals(0, ShuffleOrderHelper.nextCachedIndex(before, setOf("a", "b")))
        PlaybackSessionStore.enqueueSave(
            core,
            SessionSnapshot(ids, 2, 42_000L, false, "Drive Mix", order, listOf(3)),
        )
        val restored = requireNotNull(PlaybackSessionStore.restoreSession(core, "org.soulbeet.art"))
        val after = fakePlayer(
            restored.items,
            restored.startIndex,
            restored.shuffleOrder.isNotEmpty(),
            ShuffledOrderTimeline(restored.shuffleOrder.toIntArray()),
        )
        assertEquals(42_000L, restored.startPositionMs)
        assertEquals(order, restored.shuffleOrder)
        assertEquals(0, ShuffleOrderHelper.nextCachedIndex(after, setOf("a", "b")))
        assertEquals(1, ShuffleOrderHelper.nextCachedIndex(after, setOf("b")))
        assertNull(ShuffleOrderHelper.nextCachedIndex(after, setOf("c")))
        assertEquals(listOf(3), EndlessQueueHelper.collectUnplayedEndlessIndicesDescending(after))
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

    @Test
    fun removeUpcomingTrackFromQueuePreservesCurrentAndPurgesManualAndEndlessCopies() {
        val queue = mutableListOf(
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("drop-1"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("drop-1"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("other-1"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("drop-1"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("drop-1"), "org.soulbeet.art", isEndless = true),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("keep-1"), "org.soulbeet.art", isEndless = true),
        )
        var currentIndex = 1
        var paused = false
        var seekedNext = false
        val player = mutableFakePlayer(
            queue = queue,
            getCurrentIndex = { currentIndex },
            setCurrentIndex = { currentIndex = it },
            onPause = { paused = true },
            onSeekNext = { seekedNext = true },
        )

        val removed = AutoBrowseTree.removeUpcomingTrackFromQueue(player, "drop-1")

        assertEquals(3, removed)
        assertFalse("Must never pause current playback", paused)
        assertFalse("Must never skip active track", seekedNext)
        assertEquals(0, currentIndex)
        assertEquals(
            listOf("drop-1", "other-1", "keep-1"),
            queue.map { AutoBrowseTree.resolveTrackId(it) },
        )
    }

    @Test
    fun aSongDroppedElsewhereLeavesAPausedQueueAndTheNextOneWaitsInItsPlace() {
        val cases = mapOf(
            listOf("a", "gone", "b", "gone") to listOf("a", "b"),
            listOf("b", "gone") to listOf("b"),
            listOf("gone") to emptyList(),
        )
        for ((ids, left) in cases) {
            val queue = ids.mapTo(mutableListOf()) {
                AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack(it), "org.soulbeet.art", isEndless = false)
            }
            var currentIndex = ids.indexOf("gone")
            var started = false
            val player = mutableFakePlayer(
                queue = queue,
                getCurrentIndex = { currentIndex },
                setCurrentIndex = { currentIndex = it },
                onPause = {},
                onSeekNext = {},
                onPlay = { started = true },
                playing = false,
            )
            assertEquals(ids.count { it == "gone" }, AutoBrowseTree.removeUpcomingTrackFromQueue(player, "gone"))
            assertEquals(left, queue.map { AutoBrowseTree.resolveTrackId(it) })
            if (ids.last() == "gone" && ids.size == 4) assertEquals("b", AutoBrowseTree.resolveTrackId(queue[currentIndex]))
            assertFalse("it stays paused", started)
        }
    }

    @Test
    fun removeTrackFromQueueRemovesAllOccurrencesAndAdvancesCurrent() {
        val queue = mutableListOf(
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("a"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("drop-2"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("b"), "org.soulbeet.art", isEndless = false),
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack("drop-2"), "org.soulbeet.art", isEndless = true),
        )
        var currentIndex = 1
        var seekedNext = false
        val player = mutableFakePlayer(
            queue = queue,
            getCurrentIndex = { currentIndex },
            setCurrentIndex = { currentIndex = it },
            onPause = {},
            onSeekNext = {
                seekedNext = true
                if (currentIndex + 1 < queue.size) currentIndex += 1
            },
        )

        val advanced = AutoBrowseTree.removeTrackFromQueue(player, "drop-2")

        assertTrue(advanced)
        assertTrue(seekedNext)
        assertEquals(listOf("a", "b"), queue.map { AutoBrowseTree.resolveTrackId(it) })
        assertEquals(1, currentIndex)
    }

    @Test
    fun pendingDropTrackIdsExcludedFromEndlessRequestAndResponse() {
        val repo = SoulbeetMediaRepository()
        repo.addPendingDropTrackId("drop-undo-1")
        repo.addPendingDropTrackId("  drop-undo-2  ")
        assertEquals(setOf("drop-undo-1", "drop-undo-2"), repo.pendingDropTrackIds.value)

        val excludeIds = EndlessQueueHelper.buildExcludeSongIds(
            currentQueueIds = listOf("q-1", "q-2"),
            sessionHistoryIds = listOf("h-1", "q-1"),
            pendingDropTrackIds = repo.pendingDropTrackIds.value,
        )
        assertEquals(listOf("q-1", "q-2", "h-1", "drop-undo-1", "drop-undo-2"), excludeIds)

        fun endlessTrack(id: String) = FfiEndlessTrack(
            songId = id,
            title = "Track $id",
            artist = "Artist",
            album = null,
            albumId = null,
            coverArtId = null,
            duration = 180L,
            rating = 0u,
            starred = false,
            isDiscovery = false,
            reasonLabel = "Sonic match",
            rgTrackGain = null,
            rgAlbumGain = null,
            rgTrackPeak = null,
            rgAlbumPeak = null,
            score = 0.85f,
        )

        val fresh = EndlessQueueHelper.filterFreshEndlessTracks(
            tracks = listOf(
                endlessTrack("q-1"),
                endlessTrack("drop-undo-1"),
                endlessTrack("fresh-1"),
                endlessTrack("drop-undo-2"),
                endlessTrack(""),
            ),
            existingQueueIds = setOf("q-1"),
            pendingDropTrackIds = repo.pendingDropTrackIds.value,
        )
        assertEquals(listOf("fresh-1"), fresh.map { it.songId })

        repo.removePendingDropTrackId("drop-undo-1")
        assertEquals(setOf("drop-undo-2"), repo.pendingDropTrackIds.value)
        repo.reset()
        assertTrue(repo.pendingDropTrackIds.value.isEmpty())
    }

    private fun mutableFakePlayer(
        queue: MutableList<MediaItem>,
        getCurrentIndex: () -> Int,
        setCurrentIndex: (Int) -> Unit,
        onPause: () -> Unit,
        onSeekNext: () -> Unit,
        onPlay: () -> Unit = {},
        playing: Boolean = true,
    ): Player = Proxy.newProxyInstance(
        Player::class.java.classLoader,
        arrayOf(Player::class.java),
    ) { _, method, args ->
        when (method.name) {
            "getMediaItemCount" -> queue.size
            "getCurrentMediaItemIndex" -> getCurrentIndex()
            "getMediaItemAt" -> queue[(args!![0] as Int)]
            "removeMediaItem" -> {
                val idx = args!![0] as Int
                queue.removeAt(idx)
                val cur = getCurrentIndex()
                if (idx < cur) setCurrentIndex(cur - 1)
                Unit
            }
            "getNextMediaItemIndex" -> {
                val cur = getCurrentIndex()
                if (cur + 1 < queue.size) cur + 1 else C.INDEX_UNSET
            }
            "getPlayWhenReady" -> playing
            "isPlaying" -> playing
            "getPlaybackState" -> Player.STATE_READY
            "seekToNextMediaItem" -> {
                onSeekNext()
                Unit
            }
            "seekTo" -> {
                if (args != null && args.size == 2 && args[0] is Int) {
                    setCurrentIndex(args[0] as Int)
                    onSeekNext()
                }
                Unit
            }
            "play" -> onPlay()
            "prepare" -> Unit
            "pause" -> {
                onPause()
                Unit
            }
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
