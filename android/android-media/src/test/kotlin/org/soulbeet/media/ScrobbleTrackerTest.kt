package org.soulbeet.media

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiOutboxMutation

class ScrobbleTrackerTest {

    @Test
    fun firesExactlyOnceAtFiftyPercentRealListeningTime() {
        var epochSec = 1_700_000_100L
        var monoMs = 10_000L
        val tracker = ScrobbleTracker(
            clockEpochMs = { epochSec * 1_000L },
            monotonicClockMs = { monoMs },
        )

        tracker.onTrackStarted("track-1", durationMs = 200_000L, isPlaying = true)

        // 99.999s of real playback (< 100s) -> must NOT fire
        monoMs += 99_999L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 200_000L))
        assertFalse(tracker.hasScrobbled())

        // +1ms -> 100s reached (50%) -> fires exactly once
        monoMs += 1L
        val first = tracker.onTick(isPlaying = true, durationMs = 200_000L)
        assertNotNull(first)
        assertEquals("track-1", first!!.songId)
        assertEquals(1_700_000_100L, first.playedAtUnixSec)
        assertEquals(
            FfiOutboxMutation.Scrobble(
                songId = "track-1",
                submission = true,
                playedAtUnix = 1_700_000_100L,
            ),
            first.toOutboxMutation(),
        )
        assertTrue(tracker.hasScrobbled())

        // Further listening in the same play MUST NOT re-fire
        epochSec += 60
        monoMs += 60_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 200_000L))
    }

    @Test
    fun seekingStraightToNinetyPercentDoesNotScrobbleWithoutRealListeningTime() {
        var monoMs = 1_000L
        val tracker = ScrobbleTracker(
            clockEpochMs = { 1_700_000_200L * 1_000L },
            monotonicClockMs = { monoMs },
        )

        // Track started and user immediately seeks to 90% after only 2 seconds of listening
        tracker.onTrackStarted("track-seek", durationMs = 200_000L, isPlaying = true)
        monoMs += 2_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 200_000L))
        assertEquals(2_000L, tracker.accumulatedPlayMs())
        assertFalse(tracker.hasScrobbled())
    }

    @Test
    fun resumingAtSeventyFivePercentAfterIgnitionDoesNotDuplicateScrobbleImmediately() {
        var monoMs = 5_000L
        val tracker = ScrobbleTracker(
            clockEpochMs = { 1_700_000_300L * 1_000L },
            monotonicClockMs = { monoMs },
        )

        // Car ignition restores playback at 75% (150s of 200s); only 50s remain so track ends before 100s real listening.
        tracker.onTrackStarted("resumed-track", durationMs = 200_000L, isPlaying = true)
        monoMs += 50_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 200_000L))
        assertFalse(tracker.hasScrobbled())
    }

    @Test
    fun pauseStopsAccumulationAndResumeContinuesAccurately() {
        var monoMs = 0L
        val tracker = ScrobbleTracker(
            clockEpochMs = { 1_700_000_400L * 1_000L },
            monotonicClockMs = { monoMs },
        )

        tracker.onTrackStarted("paused-track", durationMs = 120_000L, isPlaying = true)

        // Listen for 40s then pause
        monoMs += 40_000L
        assertNull(tracker.onPlayingStateChanged(isPlaying = false, durationMs = 120_000L))
        assertEquals(40_000L, tracker.accumulatedPlayMs())

        // Stay paused for 5 minutes -> must NOT advance accumulated time
        monoMs += 300_000L
        assertNull(tracker.onTick(isPlaying = false, durationMs = 120_000L))
        assertEquals(40_000L, tracker.accumulatedPlayMs())

        // Resume and listen for 19s (total 59s < 60s)
        assertNull(tracker.onPlayingStateChanged(isPlaying = true, durationMs = 120_000L))
        monoMs += 19_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 120_000L))

        // +1s -> 60s real listening (50% of 120s) -> scrobbles!
        monoMs += 1_000L
        assertNotNull(tracker.onTick(isPlaying = true, durationMs = 120_000L))
    }

    @Test
    fun firesAt240SecondsForLongTracksBeforeHalfway() {
        var monoMs = 0L
        val tracker = ScrobbleTracker(
            clockEpochMs = { 1_700_001_000L * 1_000L },
            monotonicClockMs = { monoMs },
        )

        // 12-minute track (720s -> 50% is 360s, but 240s rule fires first)
        tracker.onTrackStarted("long-track", durationMs = 720_000L, isPlaying = true)

        monoMs += 239_999L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 720_000L))

        monoMs += 1L
        val event = tracker.onTick(isPlaying = true, durationMs = 720_000L)
        assertNotNull(event)
        assertEquals("long-track", event!!.songId)

        // Never fires a second time even after crossing 50%
        monoMs += 200_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 720_000L))
    }

    @Test
    fun ignoresInterludesShorterThanThirtySeconds() {
        var monoMs = 0L
        val tracker = ScrobbleTracker(
            clockEpochMs = { 1_700_001_500L * 1_000L },
            monotonicClockMs = { monoMs },
        )

        tracker.onTrackStarted("interlude", durationMs = 29_999L, isPlaying = true)
        monoMs += 29_999L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 29_999L))
        assertFalse(tracker.hasScrobbled())
    }

    @Test
    fun resetsCleanlyOnTrackTransitionIncludingReplayOfSameTrack() {
        var epochSec = 1_700_002_000L
        var monoMs = 0L
        val tracker = ScrobbleTracker(
            clockEpochMs = { epochSec * 1_000L },
            monotonicClockMs = { monoMs },
        )

        tracker.onTrackStarted("track-a", durationMs = 120_000L, isPlaying = true)
        monoMs += 60_000L
        assertNotNull(tracker.onTick(isPlaying = true, durationMs = 120_000L))
        monoMs += 20_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 120_000L))

        // Transition to new track resets scrobble flag
        epochSec = 1_700_002_200L
        tracker.onTrackStarted("track-b", durationMs = 100_000L, isPlaying = true)
        assertFalse(tracker.hasScrobbled())
        monoMs += 50_000L
        val second = tracker.onTick(isPlaying = true, durationMs = 100_000L)
        assertNotNull(second)
        assertEquals("track-b", second!!.songId)
        assertEquals(1_700_002_200L, second.playedAtUnixSec)

        // Replaying track-b again starts a fresh play
        epochSec = 1_700_002_500L
        tracker.onTrackStarted("track-b", durationMs = 100_000L, isPlaying = true)
        monoMs += 55_000L
        val replay = tracker.onTick(isPlaying = true, durationMs = 100_000L)
        assertNotNull(replay)
        assertEquals(1_700_002_500L, replay!!.playedAtUnixSec)
    }

    @Test
    fun skipsScrobbleForPendingDiscoveryTracks() {
        var epochSec = 1_700_003_000L
        var monoMs = 0L
        val tracker = ScrobbleTracker(
            clockEpochMs = { epochSec * 1_000L },
            monotonicClockMs = { monoMs },
        )

        tracker.onTrackStarted(
            trackId = "disc-preview-1",
            durationMs = 200_000L,
            isPlaying = true,
            isPendingDiscovery = true,
        )
        assertTrue(tracker.isCurrentTrackDiscovery())

        // Listening well past both 50% (100s) and 240s thresholds must never scrobble
        monoMs += 300_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 200_000L))
        assertNull(tracker.onPlayingStateChanged(isPlaying = false, durationMs = 200_000L))
        assertFalse(tracker.hasScrobbled())
        assertEquals(300_000L, tracker.accumulatedPlayMs())

        // Transitioning to an owned track resumes normal permanent scrobbling
        epochSec = 1_700_003_500L
        tracker.onTrackStarted(
            trackId = "owned-1",
            durationMs = 120_000L,
            isPlaying = true,
            isPendingDiscovery = false,
        )
        assertFalse(tracker.isCurrentTrackDiscovery())
        monoMs += 60_000L
        val ownedEvent = tracker.onTick(isPlaying = true, durationMs = 120_000L)
        assertNotNull(ownedEvent)
        assertEquals("owned-1", ownedEvent!!.songId)
        assertTrue(tracker.hasScrobbled())
    }

    @Test
    fun markPendingDiscoverySuppressesLateRefreshedDiscoveryTrack() {
        var monoMs = 0L
        val tracker = ScrobbleTracker(
            clockEpochMs = { 1_700_004_000L * 1_000L },
            monotonicClockMs = { monoMs },
        )

        // Track initially starts before background SQLite refresh confirms discovery status
        tracker.onTrackStarted(
            trackId = "late-disc-1",
            durationMs = 180_000L,
            isPlaying = true,
            isPendingDiscovery = false,
        )
        monoMs += 5_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 180_000L))

        // Background refresh marks track as pending discovery
        tracker.markPendingDiscovery("late-disc-1")
        assertTrue(tracker.isCurrentTrackDiscovery())

        // Even after crossing 50% (90s), no scrobble fires
        monoMs += 150_000L
        assertNull(tracker.onTick(isPlaying = true, durationMs = 180_000L))
        assertFalse(tracker.hasScrobbled())
    }

    private val optedIn = FfiDiscoveryHistory("https://music.test", "user", "session", true, 2L)

    @Test
    fun enabledAfterFirstPlaybackStartsWithNextOccurrenceAndNeverUsesOrdinaryOutbox() {
        var time = 0L
        var policy = optedIn.copy(enabled = false, generation = 1L)
        val tracker = ScrobbleTracker({ 123_456L }, { time }, { policy })
        tracker.onTrackStarted("preview", 45_000L, true, true)
        val skipped = tracker.snapshot()!!
        policy = optedIn
        time += 45_000L
        assertNull(tracker.onTick())
        assertNull(skipped.generation)

        tracker.onTrackStarted("preview", 45_000L, true, true, "row")
        time += 22_499L
        assertNull(tracker.onTick())
        time++
        val event = requireNotNull(tracker.onTick())
        val report = requireNotNull(event.preview)
        assertTrue(report.playId != skipped.playId)
        assertEquals("row", report.discoveryTrackId)
        assertEquals(123_456L, report.startedAtMs)
        assertEquals(2L, report.generation)
        assertEquals("session", report.expectedSessionId)
        assertTrue(runCatching { event.toOutboxMutation() }.isFailure)
        assertNull(tracker.onTick())

        tracker.onTrackStarted("preview", 45_000L, true, false)
        time += 22_500L
        assertNull(requireNotNull(tracker.onTick()).preview)
        assertTrue(tracker.snapshot()!!.playId != report.playId)
    }

    @Test
    fun unresolvedPreviewKeepsListeningTimeAndOriginThroughKeepAndPause() {
        var time = 0L
        val tracker = ScrobbleTracker({ time + 1L }, { time }, { optedIn })
        tracker.onTrackStarted("a", 200_000L, false, null)
        time += 75_000L
        assertNull(tracker.snapshot())
        tracker.onPlayingStateChanged(true)
        time += 100_000L
        assertNull(tracker.onPlayingStateChanged(false))
        tracker.markPendingDiscovery("other")
        assertNull(tracker.onTick())
        tracker.markPendingDiscovery("a", "row")
        tracker.markLibraryTrack("a")
        time += 200_000L
        val preview = requireNotNull(tracker.onTick()?.preview)
        assertEquals("row", preview.discoveryTrackId)
        assertEquals(75_001L, preview.startedAtMs)
        assertEquals(100_000L, tracker.accumulatedPlayMs())
        assertNull(tracker.onTick())
    }

    @Test
    fun transferAndRestartReusePlayIdAndOnlyCreditActualListening() {
        var time = 0L
        fun tracker() = ScrobbleTracker({ 11L }, { time }, { optedIn })
        val sender = tracker()
        sender.onTrackStarted("a", 200_000L, true, true)
        time += 60_000L
        val state = requireNotNull(sender.snapshot())
        sender.freezeTransfer(state.playId, true)
        time += 90_000L
        assertNull(sender.onTick(true))
        assertEquals(60_000L, sender.accumulatedPlayMs())

        val receiver = tracker()
        receiver.onTrackStarted("a", 200_000L, false, false, resumed = true, activePlay = state)
        time += 200_000L
        assertNull(receiver.onPlayingStateChanged(true))
        time += 39_999L
        assertNull(receiver.onTick())
        time++
        assertEquals(state.playId, receiver.onTick()?.preview?.playId)
        val restarted = tracker()
        restarted.onTrackStarted("a", 200_000L, true, false, resumed = true, activePlay = receiver.snapshot())
        time += 110_000L
        assertNull(restarted.onTick())
    }

    @Test
    fun pausedPreviewLosesItsEligibilityWhenSettingsChange() {
        val tracker = ScrobbleTracker({ 123_456L }, { 0L }, { optedIn })
        tracker.onTrackStarted("same", 45_000L, true, true)
        tracker.onPlayingStateChanged(false)
        val repository = SoulbeetMediaRepository()
        repository.updatePlay(tracker.snapshot())
        assertTrue(repository.playbackState.value.previewCanCount)
        repository.onDiscoveryHistoryChanged(optedIn.copy(enabled = false, generation = 3L))
        assertFalse(repository.playbackState.value.previewCanCount)
        repository.onDiscoveryHistoryChanged(optedIn.copy(generation = 4L))
        assertFalse(repository.playbackState.value.previewCanCount)
    }

    @Test
    fun queuedCopyAfterKeepUsesVerifiedOriginForEachPlay() {
        var time = 0L
        val tracker = ScrobbleTracker({ 123_456L }, { time }, { optedIn })
        tracker.onTrackStarted("same", 45_000L, true, null)
        tracker.markPendingDiscovery("same", "row")
        tracker.markLibraryTrack("same")
        time += 22_500L
        assertNotNull(tracker.onTick()?.preview)
        tracker.onTrackStarted("same", 45_000L, true, null)
        time += 22_500L
        assertNull(tracker.onTick())
        tracker.markLibraryTrack("same")
        assertNull(requireNotNull(tracker.onTick()).preview)
        assertFalse(tracker.isCurrentTrackDiscovery())
    }

    @Test
    fun legacyResumeRevocationSessionChangeAndShortPreviewAllFailClosed() {
        var time = 0L
        var policy = optedIn
        val tracker = ScrobbleTracker({ 11L }, { time }, { policy })
        tracker.onTrackStarted("a", 200_000L, true, true, resumed = true)
        time += 110_000L
        assertNull(tracker.onTick())
        tracker.onTrackStarted("a", 29_999L, true, true)
        time += 29_999L
        assertNull(tracker.onTick())
        for (replacement in listOf(
            optedIn.copy(enabled = false), optedIn.copy(generation = 4L),
            optedIn.copy(userId = "other"), optedIn.copy(sessionId = "other"),
            optedIn.copy(server = "https://other.test"),
        )) {
            policy = optedIn
            tracker.onTrackStarted("a", 200_000L, true, true)
            policy = replacement
            time += 100_000L
            assertNull(tracker.onTick())
            assertNull(tracker.snapshot()?.generation)
        }
    }
}
