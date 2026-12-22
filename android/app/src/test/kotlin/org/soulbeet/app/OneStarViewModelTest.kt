package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiOutboxMutation

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class OneStarViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private lateinit var vm: MainViewModel

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
        vm = MainViewModel(ApplicationProvider.getApplicationContext<Application>())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = dispatcher
    }

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun TestScope.playing(song: String, rating: Int = 3, pick: Boolean = false, connected: Boolean = true) {
        runCurrent()
        vm.updateUiStateForTest {
            it.copy(
                connectState = FfiConnectState(connected, emptyList(), null, emptyMap()),
                playback = it.playback.copy(
                    currentTrackId = song,
                    title = "The $song",
                    userRating = rating,
                    isPendingDiscovery = pick,
                ),
            )
        }
    }

    private fun TestScope.elapse(ms: Long) {
        runCurrent()
        ShadowSystemClock.advanceBy(Duration.ofMillis(ms))
        advanceTimeBy(ms)
        // A rating is stored outside the screen, on a thread of its own.
        repeat(20) {
            runCurrent()
            Thread.sleep(5)
        }
    }

    private val notice get() = vm.uiState.value.undoNotice
    private val stars get() = vm.uiState.value.effectivePlayback.userRating
    private val sent get() = core.enqueuedMutations.map { (it as FfiOutboxMutation.Rate).songId to it.rating.toInt() }

    @Test
    fun undoWithinFiveSecondsStoresNothingAndTheStarsReturn() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(4_900)
        assertEquals(1, stars)
        assertEquals(UndoMessage.OneStar("The lantern", certain = true), notice?.message)
        assertTrue(core.enqueuedMutations.isEmpty())

        vm.undo(checkNotNull(notice).key)
        elapse(20_000)
        assertEquals(3, stars)
        assertNull(notice)
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun afterFiveSecondsTheRatingIsStoredOnce() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(5_001)
        elapse(20_000)
        assertEquals(listOf("lantern" to 1), sent)
        assertNull(notice)
    }

    @Test
    fun anAppThatCannotKnowSaysSoAndWaitsToo() = runTest(dispatcher) {
        core.oneStarKnown = null
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(100)
        assertEquals(UndoMessage.OneStar("The lantern", certain = false), notice?.message)

        // Off, but a change on another device would not be heard of.
        core.oneStarKnown = false
        playing("frame", connected = false)
        vm.rateTrack("frame", 1)
        elapse(100)
        assertEquals(UndoMessage.OneStar("The frame", certain = false), notice?.message)
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun whatCannotLoseAFileIsStoredAtOnce() = runTest(dispatcher) {
        core.oneStarKnown = false
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(10)
        core.oneStarKnown = true
        for (rating in listOf(0, 2, 5)) {
            vm.rateTrack("lantern", rating)
            elapse(10)
        }
        playing("pick", pick = true)
        vm.rateTrack("pick", 1, discoveryTrackId = "dt-1")
        elapse(10)
        assertEquals(listOf("lantern" to 1, "lantern" to 0, "lantern" to 2, "lantern" to 5, "pick" to 1), sent)
        assertNull(notice)
    }

    @Test
    fun aNewerRatingReplacesTheOneThatWaits() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(1_000)
        vm.rateTrack("lantern", 4)
        elapse(20_000)
        assertEquals(listOf("lantern" to 4), sent)
        assertNull(notice)
    }

    @Test
    fun twoSongsEachHaveTheirOwnFiveSeconds() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(3_000)
        playing("frame", rating = 5)
        vm.rateTrack("frame", 1)
        elapse(2_001)
        assertEquals(listOf("lantern" to 1), sent)
        assertEquals(UndoMessage.OneStar("The frame", certain = true), notice?.message)
        vm.undo(checkNotNull(notice).key)
        elapse(20_000)
        assertEquals(listOf("lantern" to 1), sent)
        assertEquals(5, stars)
    }

    @Test
    fun aSongThatIsGoneAndASignOutLeaveNothingToSend() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("lantern")
        vm.rateTrack("lantern", 1)
        vm.applyRemoteCurationPatch(FfiCurationPatch("lantern", starred = null, rating = null, dropped = true, kept = null))
        elapse(20_000)
        playing("frame")
        vm.rateTrack("frame", 1)
        elapse(100)
        vm.disconnectSession()
        elapse(20_000)
        assertTrue(core.enqueuedMutations.isEmpty())
        assertTrue(vm.uiState.value.waitingOneStars.isEmpty())
        assertEquals(OneStarUi(), vm.uiState.value.oneStar)
    }

    @Test
    fun theSwitchShowsWhatTheServerSaidAndNothingElse() = runTest(dispatcher) {
        runCurrent()
        core.oneStarServer = { true }
        vm.openOneStarSetting()
        elapse(10)
        val opened = vm.uiState.value
        assertTrue(opened.showSettingsSheet && opened.settingsAtOneStar)
        assertEquals(OneStarUi(enabled = true), opened.oneStar)
        assertTrue("Looking writes nothing", core.oneStarWrites.isEmpty())

        val answer = CompletableDeferred<Boolean>()
        core.oneStarSave = { answer.await() }
        vm.setOneStarDeletion(false)
        vm.setOneStarDeletion(false)
        elapse(10)
        assertEquals(OneStarUi(enabled = true, saving = true), vm.uiState.value.oneStar)
        answer.completeExceptionally(IllegalStateException("No answer"))
        elapse(10)
        assertEquals(OneStarUi(enabled = true, refused = false), vm.uiState.value.oneStar)
        assertEquals(listOf(false), core.oneStarWrites)

        core.oneStarSave = { it }
        vm.setOneStarDeletion(false)
        elapse(10)
        assertEquals(OneStarUi(enabled = false), vm.uiState.value.oneStar)
    }

    @Test
    fun aFailedReadIsNotOff() = runTest(dispatcher) {
        runCurrent()
        core.oneStarServer = { error("No answer") }
        vm.loadOneStarDeletion()
        assertTrue(vm.uiState.value.oneStar.loading)
        elapse(10)
        assertEquals(OneStarUi(enabled = null), vm.uiState.value.oneStar)
        vm.setShowSettingsSheet(false)
        assertFalse(vm.uiState.value.settingsAtOneStar)
    }
}
