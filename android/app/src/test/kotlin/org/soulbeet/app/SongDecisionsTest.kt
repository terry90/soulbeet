package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancel
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.DeletionRefusal
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiRefusedDecision
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.HeartRefusal
import org.soulbeet.core.RefusedDeletion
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

    @Before
    fun setUp() = SoulbeetApplication.setForegroundForTesting(true)

    @After
    fun tearDown() = SoulbeetApplication.setForegroundForTesting(false)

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

    @Test
    fun whatComesBackLocksTheRowsAndOnlyItsKeepPasses() {
        var now = 10_000L
        val decisions = SongDecisions(now = { now }) { _, _ -> }
        decisions.begin(pick, SongDecision.KEEP)
        decisions.end(pick)
        now += NEXT_SONG_LOCK_MS
        decisions.begin(next, SongDecision.KEEP)
        now += NEXT_SONG_LOCK_MS
        assertFalse(decisions.isLocked)
        decisions.cameBack()
        assertFalse("a row above it came back", decisions.takes(next, SongDecision.DROP))

        now += NEXT_SONG_LOCK_MS
        decisions.undone(pick.ids)
        assertFalse(decisions.takes(pick, SongDecision.DROP))
        assertFalse(decisions.takes(next, SongDecision.KEEP))
        assertTrue(decisions.begin(pick, SongDecision.KEEP))
        assertFalse("once", decisions.takes(pick, SongDecision.KEEP))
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

    private val seasonal = DecisionSong("song-a", "Paper Lanterns", "Static Harbor", "pick-a", isSeasonal = true)

    /** The song plays from its mix, which is open. */
    private fun TestScope.playingFromChristmasMix(): Screen {
        val screen = playing(seasonal)
        val track = sampleTrack("song-a", "Paper Lanterns", "Static Harbor").copy(isDiscovery = true, isSeasonal = true)
        val mix = SoulbeetApiClient().parseContextualMix(JSONObject("""{"slug": "winter_holiday", "kind": "seasonal"}"""))
        screen.vm.updateUiStateForTest {
            it.copy(
                queueTracks = listOf(track),
                selectedMixDetail = MixDetailUi(mix, listOf(track), isLoading = false),
                config = it.config.copy(offlineOnly = true),
            )
        }
        screen.core.waitingPicks = listOf(waiting(seasonal).copy(mixSlug = "winter_holiday"))
        assertEquals(seasonal.copy(discoveryTrackId = null), screen.vm.uiState.value.playingSong)
        return screen
    }

    private val Screen.mixSongs get() = vm.uiState.value.withoutLeavingSongs().selectedMixDetail?.tracks.orEmpty()

    @Test
    fun aSeasonalSongJoinsTheLibraryAndStaysInItsMix() = runTest(testDispatcher) {
        val screen = playingFromChristmasMix()
        screen.vm.decisions.decide(seasonal, SongDecision.ADD_TO_LIBRARY)
        assertFalse("an ordinary song", checkNotNull(screen.vm.uiState.value.playingSong).isSeasonal)
        assertEquals("still in its mix", listOf(false), screen.mixSongs.map { it.isDiscovery })
        advanceTimeBy(500)
        assertEquals(
            listOf<FfiOutboxMutation>(FfiOutboxMutation.Keep("song-a", "pick-a", null)),
            screen.core.enqueuedMutations,
        )
        assertEquals("Added to your library", screen.notice?.message)
        assertFalse(screen.playback.isPendingDiscovery || screen.playback.isStarred)
    }

    @Test
    fun theHeartOfASeasonalSongSaysThatItJoinedTheLibrary() = runTest(testDispatcher) {
        for (fromQuickPlay in listOf(false, true)) {
            val screen = playingFromChristmasMix()
            if (fromQuickPlay) {
                screen.vm.toggleQuickPlayHeart(screen.mixSongs.single())
            } else {
                screen.vm.decisions.decide(seasonal, SongDecision.FAVORITE)
            }
            assertEquals("still in its mix", 1, screen.mixSongs.size)
            advanceTimeBy(500)
            assertTrue(screen.core.enqueuedMutations.single() is FfiOutboxMutation.Star)
            assertEquals("Added to favorites and your library", screen.notice?.message)
            val song = checkNotNull(screen.vm.uiState.value.playingSong)
            assertTrue(song.isStarred && !song.isSeasonal && !song.isDiscovery)

            screen.vm.dismissNotice()
            screen.vm.decisions.decide(song, SongDecision.FAVORITE)
            advanceTimeBy(500)
            assertNull("it only takes the heart off", screen.notice)
            screen.close()
        }
    }

    /** All of it without a connection: nothing of the library is touched, so nobody has to be asked. */
    @Test
    fun aSeasonalSongLeavesItsMixAfterAQuestionAndWithUndo() = runTest(testDispatcher) {
        val screen = playingFromChristmasMix()
        fun remove() {
            screen.vm.decisions.decide(seasonal, SongDecision.REMOVE)
            val asked = checkNotNull(screen.vm.uiState.value.songRemoval?.preview)
            assertTrue(asked.isSeasonal && !asked.offlineFallback)
            screen.vm.confirmGuardedRemoval(asked)
            runCurrent()
        }
        remove()
        val words = checkNotNull(screen.vm.uiState.value.undoNotice).message
        assertEquals(UndoMessage.Text(R.string.undo_removed_from_mix, "Paper Lanterns"), words)
        assertEquals(emptyList<FfiTrack>(), screen.mixSongs)
        // Its queue is gone.
        screen.cuts.openCuts.value = emptySet()
        screen.vm.undo("removal:song-a")
        assertEquals("Restored “Paper Lanterns”", screen.notice?.message)
        assertEquals(1, screen.mixSongs.size)
        assertEquals(emptyList<FfiOutboxMutation>(), screen.core.enqueuedMutations)

        passes(NEXT_SONG_LOCK_MS)
        remove()
        // It ends partly on a thread of the app, which the clock of the test does not wait for.
        while (screen.vm.uiState.value.removals.isNotEmpty()) {
            advanceUntilIdle()
            Thread.sleep(5)
        }
        assertEquals(
            listOf<FfiOutboxMutation>(FfiOutboxMutation.Drop("song-a", "pick-a", confirmDelete = false)),
            screen.core.enqueuedMutations,
        )
        assertEquals(emptyList<FfiTrack>(), screen.mixSongs)
    }

    @Test
    fun aSeasonalSongTheServerRefusesIsSeasonalAgain() = runTest(testDispatcher) {
        val screen = playingFromChristmasMix()
        screen.vm.decisions.decide(seasonal, SongDecision.ADD_TO_LIBRARY)
        advanceUntilIdle()
        screen.core.refused = listOf(refused(seasonal))
        screen.vm.showRefusedChanges(screen.core)
        assertEquals("Couldn’t add “Paper Lanterns” to your library: Something went wrong. Try again.", screen.notice?.message)
        assertFalse("nobody is asked to keep it", screen.playback.isPendingDiscovery)
        assertTrue(checkNotNull(screen.vm.uiState.value.playingSong).isSeasonal)
    }

    private fun refused(song: DecisionSong, waitsAgain: Boolean = true) =
        FfiRefusedDecision(song.trackId, song.discoveryTrackId, song.title, song.artist, waitsAgain)

    private fun waiting(song: DecisionSong) = FfiDiscoveryTrack(
        id = checkNotNull(song.discoveryTrackId), songId = song.trackId, artist = song.artist, title = song.title,
        album = "", folderPath = null, profileSlug = "fresh_picks", mixSlug = null, status = "pending",
        createdAt = null, expiresAt = null, reasonJson = null, excludeFromCoreTaste = false, updatedAt = 0L,
    )

    @Test
    fun whatTheServerRefusesWaitsForItsDecisionAgain() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.vm.decisions.decide(pick, SongDecision.FAVORITE_AND_KEEP)
        advanceUntilIdle()
        assertFalse("nothing was refused yet", screen.vm.showRefusedChanges(screen.core))
        assertNull(screen.notice)
        screen.core.waitingPicks = listOf(waiting(pick))
        screen.core.refusedHearts = listOf(RefusedHeart("song-a", "Paper Lanterns", true, HeartRefusal.REFUSED))
        screen.vm.showRefusedChanges(screen.core)
        assertTrue(screen.playback.isPendingDiscovery)
        assertFalse(screen.playback.isStarred)
        assertTrue(checkNotNull(screen.notice).isError)
        assertTrue(screen.notice?.message.orEmpty().contains("Paper Lanterns"))

        screen.vm.decisions.decide(pick, SongDecision.DROP)
        assertEquals("it came back under the finger", emptyList<PendingDropAction>(), screen.vm.uiState.value.removals)
        passes(NEXT_SONG_LOCK_MS)
        screen.vm.decisions.decide(pick, SongDecision.KEEP)
        runCurrent()
        assertEquals("it can be decided again", 2, screen.core.enqueuedMutations.size)
    }

    @Test
    fun aKeepAHeartAndADeletionThatAreRefusedAreToldTogetherAndOnce() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.core.waitingPicks = listOf(waiting(pick), waiting(next))
        screen.core.refused = listOf(refused(pick))
        screen.core.refusedHearts = listOf(RefusedHeart("song-b", "Moth Lantern", true, HeartRefusal.REFUSED))
        screen.core.refusedDeletions = listOf(RefusedDeletion("song-c", "Own Song", DeletionRefusal.REFUSED))
        assertTrue(screen.vm.showRefusedChanges(screen.core))
        val told = screen.notice?.message.orEmpty()
        for (title in listOf("Paper Lanterns", "Moth Lantern", "Own Song")) {
            assertEquals("$title in: $told", 2, told.split(title).size)
        }
        screen.vm.dismissNotice()
        assertFalse(screen.vm.showRefusedChanges(screen.core))
        assertNull("it was told", screen.notice)
    }

    @Test
    fun severalRefusalsAreOneMessageAndAHeartFromLaterStays() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.vm.decisions.decide(pick, SongDecision.KEEP)
        advanceUntilIdle()
        passes(NEXT_SONG_LOCK_MS)
        screen.vm.decisions.decide(checkNotNull(screen.vm.uiState.value.playingSong), SongDecision.FAVORITE)
        advanceUntilIdle()
        screen.core.refused = listOf(refused(pick), refused(next))
        screen.vm.showRefusedChanges(screen.core)
        assertTrue(screen.playback.isPendingDiscovery && screen.playback.isStarred)
        assertEquals(
            "Some choices couldn’t be saved. Those songs are what they were before.",
            screen.notice?.message,
        )
    }

    @Test
    fun theHeartOfAnOwnSongTurnsBackWhenItIsRefused() = runTest(testDispatcher) {
        val own = pick.copy(discoveryTrackId = null, isDiscovery = false)
        val screen = playing(own)
        screen.vm.decisions.decide(own, SongDecision.FAVORITE)
        advanceUntilIdle()
        assertTrue(screen.playback.isStarred)
        screen.core.refusedHearts = listOf(RefusedHeart(own.trackId, own.title, true, HeartRefusal.REFUSED))
        screen.vm.showRefusedChanges(screen.core)
        assertFalse(screen.playback.isStarred || screen.playback.isPendingDiscovery)
        assertTrue(screen.notice?.message.orEmpty().contains("Paper Lanterns"))
    }

    @Test
    fun aRefusedKeepOfASongThatIsGoneIsTold() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.core.refused = listOf(refused(pick, waitsAgain = false))
        screen.vm.showRefusedChanges(screen.core)
        assertEquals("Couldn’t keep “Paper Lanterns”: Something went wrong. Try again.", screen.notice?.message)
    }

    @Test
    fun aRefusalWaitsUntilTheAppIsSeen() = runTest(testDispatcher) {
        SoulbeetApplication.setForegroundForTesting(false)
        val screen = playing(pick)
        screen.core.refused = listOf(refused(pick))
        screen.vm.showRefusedChanges(screen.core)
        assertNull(screen.notice)
        assertEquals("nobody was told", 1, screen.core.refused.size)

        SoulbeetApplication.setForegroundForTesting(true)
        runCurrent()
        assertTrue(screen.notice?.message.orEmpty().contains("Paper Lanterns"))
    }

    @Test
    fun theLyricsOfTheNextSongWaitUntilTheAppIsSeen() = runTest(testDispatcher) {
        val screen = playing(pick)
        val player = SoulbeetMediaRepository.shared
        fun starts(song: DecisionSong) {
            player.updateActiveTrack(
                trackId = song.trackId, title = song.title, artist = song.artist, album = "", coverArtId = null,
                durationMs = 200_000L, queueTrackIds = listOf(song.trackId), currentIndex = 0,
                isPendingDiscovery = true, isStarred = false, userRating = 0, isOfflineCached = false,
                sourceLabel = null,
            )
            runCurrent()
        }
        try {
            starts(pick)
            screen.vm.setShowLyricsPanel(true)
            SoulbeetApplication.setForegroundForTesting(false)
            starts(next)
            assertEquals("song-b", screen.playback.currentTrackId)
            assertNull("nobody asked for them", screen.vm.uiState.value.lyricsError)

            SoulbeetApplication.setForegroundForTesting(true)
            runCurrent()
            assertEquals("Go online to fetch synced lyrics", screen.vm.uiState.value.lyricsError)
        } finally {
            player.reset()
        }
    }

    @Test
    fun rightAfterADecisionNothingElseCountsEither() = runTest(testDispatcher) {
        val own = DecisionSong("song-c", "Own Song")
        val screen = playing(own)
        screen.vm.decisions.decide(pick, SongDecision.DROP)
        screen.vm.decisions.decide(own, SongDecision.REMOVE)
        screen.vm.decisions.decide(own, SongDecision.FAVORITE)
        screen.vm.decisions.decide(own, SongDecision.RADIO)
        runCurrent()
        assertNull(screen.vm.uiState.value.songRemoval)
        assertNull(screen.notice)
        assertFalse(screen.playback.isStarred)

        passes(NEXT_SONG_LOCK_MS)
        screen.vm.decisions.decide(own, SongDecision.REMOVE)
        assertNotNull(screen.vm.uiState.value.songRemoval)
    }

    @Test
    fun keepRightAfterADropTakesItBackAndKeepsTheSong() = runTest(testDispatcher) {
        val screen = playing(pick)
        screen.vm.decisions.decide(pick, SongDecision.DROP)
        screen.vm.decisions.decide(pick, SongDecision.KEEP)
        runCurrent()
        assertEquals(emptyList<PendingDropAction>(), screen.vm.uiState.value.removals)
        val keep = FfiOutboxMutation.Keep("song-a", "pick-a", null)
        assertEquals(listOf<FfiOutboxMutation>(keep), screen.core.enqueuedMutations)

        passes(NEXT_SONG_LOCK_MS)
        screen.vm.decisions.decide(next, SongDecision.DROP)
        screen.vm.undo(screen.vm.uiState.value.removals.single().undoKey)
        screen.vm.decisions.decide(pick, SongDecision.DROP)
        assertEquals("the row it came back to", emptyList<PendingDropAction>(), screen.vm.uiState.value.removals)
        screen.vm.decisions.decide(next, SongDecision.KEEP)
        runCurrent()
        assertEquals(listOf(keep, FfiOutboxMutation.Keep("song-b", "pick-b", null)), screen.core.enqueuedMutations)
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

    @Test
    fun radioWhileAnotherDeviceIsUnderControlSaysWhatToDo() = runTest(testDispatcher) {
        val own = pick.copy(discoveryTrackId = null, isDiscovery = false)
        val screen = playing(own)
        val devices = listOf(FfiConnectDevice("tv", "TV", FfiDevicePlatform.ANDROID, true, 100L, null))
        screen.vm.updateUiStateForTest {
            it.copy(controlledDeviceId = "tv", connectState = FfiConnectState(true, devices, "tv", emptyMap()))
        }
        assertTrue(screen.vm.uiState.value.isRemoteControlling)
        screen.vm.decisions.decide(next, SongDecision.RADIO)
        assertEquals("Switch to this phone to start Track Radio", screen.notice?.message)
    }
}
