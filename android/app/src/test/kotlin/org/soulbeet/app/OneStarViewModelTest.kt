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
import org.soulbeet.app.data.SettingNotSaved
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDomainRevisions
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SoulbeetMediaRepository

/** Puts a song into the player, as the media service does. */
internal fun playInPlayer(song: String, title: String, rating: Int, pick: Boolean = false, artist: String = "", album: String = "") =
    SoulbeetMediaRepository.shared.updateActiveTrack(
        trackId = song, title = title, artist = artist, album = album, coverArtId = null, durationMs = 200_000L,
        queueTrackIds = listOf(song), currentIndex = 0, isPendingDiscovery = pick, isStarred = false,
        userRating = rating, isOfflineCached = false, sourceLabel = null,
    )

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
    fun tearDown() {
        SoulbeetMediaRepository.shared.reset()
        Dispatchers.resetMain()
    }

    private fun TestScope.playing(song: String, rating: Int = 3, pick: Boolean = false) {
        runCurrent()
        vm.updateUiStateForTest {
            it.copy(connectState = FfiConnectState(true, emptyList(), null, emptyMap()))
        }
        playInPlayer(song, "The $song", rating, pick)
        runCurrent()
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
        assertEquals("what is stored is shown", 1, stars)
        assertNull(notice)
        assertNull(vm.uiState.value.notice)
    }

    @Test
    fun anAppThatCannotKnowSaysSoAndWaitsToo() = runTest(dispatcher) {
        core.oneStarKnown = null
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(100)
        assertEquals(UndoMessage.OneStar("The lantern", certain = false), notice?.message)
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

    /** Its mix came from the server, and its row here is not synced yet. */
    @Test
    fun oneStarForASeasonalSongDoesNotWarnAboutItsFile() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("carol")
        val player = SoulbeetMediaRepository.shared
        player.updateTrackContext(checkNotNull(player.playbackState.value.toTrackActionContext()).copy(isSeasonal = true))
        runCurrent()
        vm.rateTrack("carol", 1)
        elapse(10)
        assertEquals(listOf("carol" to 1), sent)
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
    fun theSameStarAgainIsUndoAndADoubleTapIsOne() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("lantern", rating = 4)
        vm.rateTrack("lantern", 1)
        elapse(200)
        vm.rateTrack("lantern", 0)
        elapse(100)
        assertEquals("the second tap of a double tap", 1, stars)
        assertEquals("rate:lantern", notice?.key)

        elapse(500)
        vm.rateTrack("lantern", 0)
        elapse(20_000)
        assertNull(notice)
        assertEquals(4, stars)
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun aRatingFromSomewhereElseEndsTheStarThatWaits() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(1_000)
        vm.applyRemoteCurationPatch(rated("lantern", 5))
        elapse(100)
        assertNull(notice)
        assertEquals(5, stars)
        elapse(20_000)
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun whatTheServerRepeatsIsNoNews() = runTest(dispatcher) {
        core.oneStarKnown = true
        playing("lantern")
        vm.rateTrack("lantern", 4)
        elapse(10)
        vm.rateTrack("lantern", 1)
        elapse(1_000)
        // The rating sent before, and the one the song had all along.
        vm.applyRemoteCurationPatch(rated("lantern", 4))
        vm.applyRemoteCurationPatch(rated("lantern", 4))
        elapse(100)
        assertEquals(1, stars)
        assertEquals("rate:lantern", notice?.key)
        elapse(5_000)
        assertEquals(listOf("lantern" to 4, "lantern" to 1), sent)
    }

    private fun rated(song: String, rating: Int) =
        FfiCurationPatch(song, starred = null, rating = rating.toUByte(), dropped = null, kept = null)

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
        vm.disconnectSessionJob?.join()
        elapse(20_000)
        assertTrue(core.enqueuedMutations.isEmpty())
        assertTrue(vm.uiState.value.waitingOneStars.isEmpty())
        assertEquals(OneStarUi(), vm.uiState.value.oneStar)
    }

    @Test
    fun aRatingThatCouldNotBeStoredIsNamedWhenAnotherSongPlays() = runTest(dispatcher) {
        val full = object : CoreClient by core {
            override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long = error("No room left")
        }
        core.oneStarKnown = true
        vm.coreClientProvider = { full }
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(1_000)
        playing("frame")
        elapse(4_500)
        val message = vm.uiState.value.notice?.message.orEmpty()
        assertTrue(message, "The lantern" in message)
        assertTrue(vm.uiState.value.waitingOneStars.isEmpty())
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

        val answer = CompletableDeferred<Unit>()
        core.oneStarSave = {
            answer.await()
            core.oneStarKnown = !it
            throw FfiException.ServerHttp(503u.toUShort(), "")
        }
        vm.setOneStarDeletion(false)
        vm.setOneStarDeletion(false)
        elapse(10)
        assertEquals(OneStarUi(enabled = true, saving = true), vm.uiState.value.oneStar)
        answer.complete(Unit)
        elapse(10)
        val refused = OneStarUi.Refusal(asked = false, why = SettingNotSaved.Status(503))
        assertEquals("the server still has it on", OneStarUi(enabled = true, refused = refused), vm.uiState.value.oneStar)
        assertEquals(listOf(false), core.oneStarWrites)

        vm.setShowSettingsSheet(false)
        assertNull("the refusal is over when the setting is left", vm.uiState.value.oneStar.refused)
        core.oneStarSave = { error("No answer") }
        vm.setOneStarDeletion(false)
        elapse(10)
        assertEquals("nobody can say", OneStarUi(), vm.uiState.value.oneStar)

        core.oneStarSave = { core.oneStarKnown = it }
        vm.setOneStarDeletion(false)
        elapse(10)
        assertEquals(OneStarUi(enabled = false, surelyOff = true), vm.uiState.value.oneStar)
    }

    @Test
    fun aRefusalIsToldInTheWordsOfTheWebsite() {
        val http = { status: Int, body: String -> FfiException.ServerHttp(status.toUShort(), body) }
        for ((problem, why) in listOf(
            http(401, "") to SettingNotSaved.SignedOut,
            http(500, "") to SettingNotSaved.Other,
            http(409, "Busy") to SettingNotSaved.Said("Busy"),
            http(502, "") to SettingNotSaved.Status(502),
            FfiException.Http("raw") to SettingNotSaved.NoAnswer,
            FfiException.InvalidInput("raw") to SettingNotSaved.Other,
        )) assertEquals(why, SettingNotSaved.of(problem))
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

    @Test
    fun theLastAnswerStaysWhileItIsReadAgainButOffIsNotSure() = runTest(dispatcher) {
        runCurrent()
        for (on in listOf(false, true)) {
            core.oneStarServer = { on }
            vm.loadOneStarDeletion()
            elapse(10)
            assertEquals(OneStarUi(enabled = on, surelyOff = !on), vm.uiState.value.oneStar)
            vm.loadOneStarDeletion()
            assertEquals(OneStarUi(enabled = on, loading = true), vm.uiState.value.oneStar)
            elapse(10)
        }
    }

    @Test
    fun withoutTheLineTheSwitchShowsWhatWasReadAndOneStarStillWaits() = runTest(dispatcher) {
        runCurrent()
        core.oneStarLine = false
        core.oneStarServer = { false }
        vm.openOneStarSetting()
        elapse(10)
        assertEquals("It can be used", OneStarUi(enabled = false), vm.uiState.value.oneStar)
        playing("lantern")
        vm.rateTrack("lantern", 1)
        elapse(100)
        assertEquals(UndoMessage.OneStar("The lantern", certain = false), notice?.message)
        vm.undo(checkNotNull(notice).key)

        vm.setOneStarDeletion(true)
        elapse(10)
        assertEquals(OneStarUi(enabled = true), vm.uiState.value.oneStar)
        vm.setOneStarDeletion(false)
        elapse(10)
        assertEquals("what was saved is shown", OneStarUi(enabled = false), vm.uiState.value.oneStar)
        core.oneStarServer = { error("No answer") }
        vm.loadOneStarDeletion()
        elapse(10)
        assertEquals("the read failed", OneStarUi(), vm.uiState.value.oneStar)
    }

    @Test
    fun aChangeThatIsToldWhileOneIsSavedIsReadAfterIt() = runTest(dispatcher) {
        runCurrent()
        core.oneStarSave = {
            vm.loadOneStarDeletion()
            core.oneStarServer = { false }
            core.oneStarKnown = it
        }
        vm.setOneStarDeletion(true)
        elapse(10)
        assertEquals(OneStarUi(enabled = false, surelyOff = true), vm.uiState.value.oneStar)
    }

    @Test
    fun theSettingIsReadAgainAfterAReconnectAndAChangeSomewhereElse() = runTest(dispatcher) {
        // What is stored on the phone is read first.
        elapse(10)
        vm.updateUiStateForTest {
            it.copy(
                config = it.config.copy(
                    serverUrl = "https://soulbeet.example",
                    authKind = StoredAuthKind.BEARER,
                    authToken = "token",
                    offlineOnly = false,
                ),
            )
        }
        core.oneStarServer = { true }
        val revisions = FfiDomainRevisions(1uL, 1uL, 1uL, 1uL, 1uL, 1uL, 1uL)
        vm.onRevisionsSync("one", revisions)
        elapse(10)
        assertEquals(true, vm.uiState.value.oneStar.enabled)
        core.oneStarServer = { false }
        vm.onRevisionsSync("one", revisions)
        elapse(10)
        assertEquals(false, vm.uiState.value.oneStar.enabled)
        core.oneStarServer = { true }
        // The same change can be told twice, and the first time it may not have been read.
        vm.onDomainChanged("settings", 1uL, curationPatch = null)
        elapse(10)
        assertEquals(true, vm.uiState.value.oneStar.enabled)
    }
}
