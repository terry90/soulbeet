package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancel
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxRow
import org.soulbeet.core.HeartRefusal
import org.soulbeet.core.RefusedHeart
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SongDecisionLock.Companion.NEXT_SONG_LOCK_MS
import org.soulbeet.media.SoulbeetMediaRepository

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SongDecisionsTest {
    private val testDispatcher = StandardTestDispatcher()
    private val pick = DecisionSong("song-a", "Paper Lanterns", "Static Harbor", "pick-a", isDiscovery = true)
    private val next = DecisionSong("song-b", "Moth Lantern", "Hollow Pines", "pick-b", isDiscovery = true)

    @get:Rule
    val models = MainViewModelRule(testDispatcher)

    @Test
    fun oneDecisionAtATimeAndNoneRightAfterAnother() {
        var now = 10_000L
        val decisions = SongDecisions(now = { now }) { _, _ -> }
        assertTrue(decisions.begin(pick, SongDecision.KEEP))
        assertEquals(SongDecision.KEEP, decisions.running(pick.copy(trackId = "")))
        assertFalse("double press", decisions.begin(pick, SongDecision.KEEP))
        assertFalse("the next song came under the finger", decisions.begin(next, SongDecision.DROP))

        now += NEXT_SONG_LOCK_MS
        assertFalse("still being saved", decisions.begin(pick, SongDecision.DROP))
        assertTrue(decisions.begin(next, SongDecision.DROP))
        assertNull("a Drop is over at once", decisions.running(next))
        decisions.end(pick)
        assertNull(decisions.running(pick))
    }

    @Test
    fun onlyAChangeThroughADecisionLocksThePlace() {
        var now = 10_000L
        val decisions = SongDecisions(now = { now }) { _, _ -> }
        decisions.placeChanged(pick, next)
        assertFalse("the song ended by itself", decisions.isLocked)

        decisions.begin(pick, SongDecision.DROP)
        now += 4_000
        assertFalse(decisions.isLocked)
        decisions.placeChanged(pick, next)
        assertTrue("the next song came late", decisions.isLocked)
        now += NEXT_SONG_LOCK_MS
        assertFalse(decisions.isLocked)
    }

    private class Screen(val vm: MainViewModel, val core: ConnectRemoteControlTest.StubCoreClient) {
        val cuts = FakeQueueCuts()
        val playback get() = vm.uiState.value.playback
        val notice get() = vm.uiState.value.notice

        /** A Drop that still waits would be sent from a real thread while the next test starts. */
        fun close() = vm.viewModelScope.cancel()
    }

    private fun TestScope.playing(song: DecisionSong): Screen {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        vm.mediaRepository = SoulbeetMediaRepository()
        val screen = Screen(vm, core)
        vm.queueCuts = screen.cuts
        runCurrent()
        vm.updateUiStateForTest {
            it.copy(
                playback = MediaPlaybackUiState(
                    currentTrackId = song.trackId,
                    title = song.title,
                    artist = song.artist,
                    isPendingDiscovery = song.isDiscovery,
                    isStarred = song.isStarred,
                ),
            )
        }
        return screen
    }

    private fun passes(ms: Long) = ShadowSystemClock.advanceBy(Duration.ofMillis(ms))

    @Test
    fun keepCountsAtOnceAndIsSentOnce() = runTest(testDispatcher) {
        val screen = playing(pick)
        val song = checkNotNull(screen.vm.uiState.value.playingSong).copy(discoveryTrackId = "pick-a")
        screen.vm.decisions.decide(song, SongDecision.KEEP)
        screen.vm.decisions.decide(song, SongDecision.KEEP)
        screen.vm.decisions.decide(song, SongDecision.DROP)
        assertFalse(screen.playback.isPendingDiscovery)
        assertFalse(screen.playback.isStarred)
        advanceUntilIdle()
        assertEquals(
            listOf<FfiOutboxMutation>(FfiOutboxMutation.Keep("song-a", "pick-a", null)),
            screen.core.enqueuedMutations,
        )
        assertNull("the button says it", screen.notice)
        assertNull(screen.vm.decisions.running(pick))
    }

    @Test
    fun aPickTheLibraryDoesNotKnowYetIsDecidedByItsDiscoveryId() = runTest(testDispatcher) {
        val screen = playing(next)
        screen.vm.decisions.decide(pick.copy(trackId = ""), SongDecision.KEEP)
        advanceUntilIdle()
        passes(NEXT_SONG_LOCK_MS)
        screen.vm.decisions.decide(pick.copy(trackId = "", discoveryTrackId = "pick-c"), SongDecision.DROP)
        val keep = FfiOutboxMutation.Keep("", "pick-a", null)
        assertEquals(listOf<FfiOutboxMutation>(keep), screen.core.enqueuedMutations)
        val drop = FfiOutboxMutation.Drop("", "pick-c", confirmDelete = false)
        assertEquals(listOf<FfiOutboxMutation>(drop), screen.vm.uiState.value.removals.single().toMutations())
        screen.close()
    }

    @Test
    fun favoriteAndKeepSendsOneHeartWithTheDiscoverySong() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.vm.decisions.decide(pick, SongDecision.FAVORITE_AND_KEEP)
        advanceUntilIdle()
        assertTrue(screen.playback.isStarred && !screen.playback.isPendingDiscovery)
        assertEquals(
            listOf<FfiOutboxMutation>(FfiOutboxMutation.Star("song-a", "pick-a")),
            screen.core.enqueuedMutations,
        )
    }

    @Test
    fun whatTheServerRefusesWaitsForItsDecisionAgain() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.vm.decisions.decide(pick, SongDecision.FAVORITE_AND_KEEP)
        advanceUntilIdle()
        screen.core.refusedMutations = listOf(
            FfiOutboxRow(1L, "key", "star", "song-a", "{}", 0L, 1L, "gone", 0L, true),
        )
        screen.vm.showRefusedChanges(screen.core)
        assertTrue(screen.playback.isPendingDiscovery)
        assertFalse(screen.playback.isStarred)
        assertTrue(checkNotNull(screen.notice).isError)
        assertTrue(screen.notice?.message.orEmpty().contains("Paper Lanterns"))

        screen.vm.showRefusedChanges(screen.core)
        passes(NEXT_SONG_LOCK_MS)
        screen.vm.decisions.decide(pick, SongDecision.KEEP)
        runCurrent()
        assertEquals("it can be decided again", 2, screen.core.enqueuedMutations.size)
    }

    @Test
    fun aRefusedHeartOfADiscoverySongIsToldOnce() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.vm.decisions.decide(pick, SongDecision.FAVORITE_AND_KEEP)
        advanceUntilIdle()
        screen.core.refusedMutations = listOf(
            FfiOutboxRow(1L, "key", "star", "song-a", "{}", 0L, 1L, "gone", 0L, true),
        )
        screen.core.refusedHearts = listOf(RefusedHeart("song-a", "Paper Lanterns", true, HeartRefusal.REFUSED))
        screen.vm.showRefusedChanges(screen.core)
        assertTrue(screen.playback.isPendingDiscovery)
        assertFalse(screen.playback.isStarred)
        assertEquals(1, screen.notice?.message.orEmpty().split("Paper Lanterns").size - 1)
    }

    @Test
    fun aDropIsOneDropWithUndoAndTheNextSongIsSafeForAMoment() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.vm.decisions.decide(pick, SongDecision.DROP)
        screen.vm.decisions.decide(pick, SongDecision.DROP)
        screen.vm.decisions.decide(next, SongDecision.DROP)
        runCurrent()
        assertEquals(listOf("song-a"), screen.vm.uiState.value.removals.map { it.trackId })
        assertEquals(emptyList<FfiOutboxMutation>(), screen.core.enqueuedMutations)

        passes(NEXT_SONG_LOCK_MS)
        screen.vm.decisions.decide(pick, SongDecision.DROP)
        assertNotNull("its time to undo goes on", screen.vm.uiState.value.undoNotice)
        assertEquals(listOf("song-a"), screen.vm.uiState.value.removals.map { it.trackId })
        screen.close()
    }

    @Test
    fun keepingASongHoldsTheNextOneToo() = runTest(testDispatcher) {
        for (first in listOf(SongDecision.KEEP, SongDecision.FAVORITE_AND_KEEP)) {
            val screen = playing(pick)
            screen.vm.decisions.decide(pick, first)
            screen.vm.decisions.decide(pick, SongDecision.FAVORITE)
            passes(NEXT_SONG_LOCK_MS - 1)
            screen.vm.decisions.decide(next, SongDecision.DROP)
            runCurrent()
            assertEquals(emptyList<String>(), screen.vm.uiState.value.removals.map { it.trackId })
            assertTrue("a double tap keeps the heart", screen.core.enqueuedMutations.none { it is FfiOutboxMutation.Unstar })

            passes(1)
            screen.vm.decisions.decide(next, SongDecision.DROP)
            assertEquals(listOf("song-b"), screen.vm.uiState.value.removals.map { it.trackId })
            screen.close()
            passes(NEXT_SONG_LOCK_MS)
        }
    }

    @Test
    fun theHeartOfALibrarySongHoldsNothing() = runTest(testDispatcher) {
        val own = pick.copy(discoveryTrackId = null, isDiscovery = false)
        val screen = playing(own)
        screen.vm.decisions.decide(own, SongDecision.FAVORITE)
        screen.vm.decisions.decide(next.copy(isDiscovery = false, isStarred = true), SongDecision.FAVORITE)
        runCurrent()
        assertEquals(
            listOf(FfiOutboxMutation.Star("song-a", null), FfiOutboxMutation.Unstar("song-b", null)),
            screen.core.enqueuedMutations,
        )
    }

    @Test
    fun anOwnSongIsNeverDroppedAndRadioOnlyFollowsThePlayer() = runTest(testDispatcher) {
        val own = pick.copy(discoveryTrackId = null, isDiscovery = false)
        val screen = playing(own)
        screen.vm.decisions.decide(own, SongDecision.DROP)
        screen.vm.decisions.decide(next, SongDecision.RADIO)
        runCurrent()
        assertEquals(emptyList<String>(), screen.vm.uiState.value.removals.map { it.trackId })
        assertEquals(emptyList<FfiOutboxMutation>(), screen.core.enqueuedMutations)
        assertNull(screen.notice)
    }
}
