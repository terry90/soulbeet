package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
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
import org.soulbeet.app.data.OfflineChange
import org.soulbeet.app.data.OfflineMode
import org.soulbeet.app.data.OfflineQuestion
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.media.PinDownloadProgress
import java.io.IOException

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class OfflineModeTest {
    private val dispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    /** The mode with a store and a server that answer when the test says so. */
    private inner class Phone(scope: TestScope, offline: Boolean) {
        var state = AppUiState().let { it.copy(config = it.config.copy(offlineOnly = offline)) }
        var saved = offline
        var moving: DeviceMove? = null
        val written = mutableListOf<Boolean>()
        val applied = mutableListOf<Boolean>()
        val answers = mutableListOf<Boolean>()
        var asked = 0
        var saveFailures = 0
        var disk: suspend (Boolean) -> Unit = {}
        var server: suspend () -> Boolean? = { true }

        val mode = OfflineMode(
            scope = scope,
            readState = { state },
            updateState = { state = it(state) },
            moving = { moving },
            save = { on ->
                written += on
                disk(on)
                saved = on
            },
            applied = { on ->
                applied += on
                state = state.copy(config = state.config.copy(offlineOnly = on))
            },
            reach = {
                asked++
                server()
            },
            onAnswer = { answers += it },
            onSaveFailed = { saveFailures++ },
        )

        val offline get() = state.config.offlineOnly
        val step get() = state.offlineChange?.step
    }

    private fun check(offline: Boolean, test: suspend TestScope.(Phone) -> Unit) =
        runTest(dispatcher) { test(Phone(this, offline)) }

    @Test
    fun theModeIsOnOnceItIsSaved() = check(offline = false) { phone ->
        val disk = CompletableDeferred<Unit>()
        phone.disk = { disk.await() }
        phone.mode.set(true)
        runCurrent()
        assertFalse(phone.offline)
        assertEquals(OfflineChange(true, OfflineChange.Step.SAVING), phone.state.offlineChange)
        disk.complete(Unit)
        runCurrent()
        assertTrue(phone.offline)
        assertNull(phone.state.offlineChange)
        assertEquals("the server is not asked", 0, phone.asked)
    }

    @Test
    fun aFailedWriteLeavesEverythingAsItWas() = check(offline = false) { phone ->
        phone.disk = { throw IOException("disk full") }
        phone.mode.set(true, inPlace = true).join()
        assertFalse(phone.offline)
        assertEquals(emptyList<Boolean>(), phone.applied)
        assertEquals(OfflineChange(true, OfflineChange.Step.FAILED), phone.state.offlineChange)
        assertEquals("it is said where the switch is", 0, phone.saveFailures)

        phone.disk = {}
        phone.mode.set(true, inPlace = true).join()
        assertTrue("trying again works", phone.offline)
        assertNull(phone.state.offlineChange)

        phone.disk = { throw IOException("disk full") }
        phone.mode.set(false).join()
        assertTrue(phone.offline)
        assertNull(phone.state.offlineChange)
        assertEquals(1, phone.saveFailures)
        assertEquals(emptyList<Boolean>(), phone.answers)
    }

    @Test
    fun aFailureIsForgotten() = check(offline = false) { phone ->
        phone.disk = { throw IOException("disk full") }
        phone.mode.set(true, inPlace = true).join()
        phone.mode.forgetFailure()
        assertNull(phone.state.offlineChange)
    }

    @Test
    fun tenPressesOnGoOnlineAreOne() = check(offline = true) { phone ->
        val server = CompletableDeferred<Boolean?>()
        phone.server = { server.await() }
        repeat(5) { phone.mode.set(false) }
        runCurrent()
        repeat(5) { phone.mode.set(false) }
        runCurrent()
        assertFalse("the setting is off before the server answers", phone.offline)
        assertTrue(phone.state.offlineChange?.goingOnline == true)
        assertEquals(emptyList<Boolean>(), phone.answers)
        server.complete(true)
        runCurrent()
        phone.mode.set(false)
        advanceUntilIdle()
        assertEquals(listOf(false), phone.written)
        assertEquals(listOf(false), phone.applied)
        assertEquals(1, phone.asked)
        assertEquals(listOf(true), phone.answers)
        assertNull(phone.state.offlineChange)
    }

    @Test
    fun withoutAnAnswerTheModeStaysOff() = check(offline = true) { phone ->
        phone.server = { false }
        phone.mode.set(false).join()
        assertFalse(phone.offline)
        assertEquals(listOf(false), phone.answers)

        phone.mode.set(true).join()
        phone.server = { null }
        phone.mode.set(false).join()
        assertEquals("nothing is known, nothing is said", listOf(false), phone.answers)
    }

    @Test
    fun anOlderAnswerChangesNothing() = check(offline = true) { phone ->
        val server = CompletableDeferred<Boolean?>()
        phone.server = { server.await() }
        phone.mode.set(false)
        runCurrent()
        phone.mode.set(true)
        server.complete(true)
        advanceUntilIdle()
        assertTrue(phone.offline)
        assertTrue(phone.saved)
        assertEquals(emptyList<Boolean>(), phone.answers)
        assertNull(phone.state.offlineChange)
    }

    @Test
    fun writesNeverRunBesideEachOther() = check(offline = false) { phone ->
        val first = CompletableDeferred<Unit>()
        phone.disk = { on -> if (on) first.await() }
        phone.mode.set(true)
        runCurrent()
        phone.mode.set(false)
        runCurrent()
        assertEquals(listOf(true), phone.written)
        first.complete(Unit)
        advanceUntilIdle()
        assertEquals(listOf(true, false), phone.written)
        assertFalse(phone.saved)
        assertFalse(phone.offline)
        assertNull(phone.state.offlineChange)
    }

    private fun song(accepted: Boolean) = TrackAcquireState.InFlight(
        requestId = "request".takeIf { accepted },
        artist = "Nora Vale",
        title = "Low Tide",
        plays = null,
    )

    @Test
    fun itAsksOnlyWhenSomethingEnds() = check(offline = false) { phone ->
        val pin: Pair<FfiPinTarget, PinDownloadProgress> = FfiPinTarget.Playlist("p") to PinDownloadProgress(1, 9)
        phone.state = phone.state.copy(pinningTargets = mapOf(pin))
        assertNull("a copy is no question of its own", OfflineQuestion.of(phone.state, null, false))

        phone.moving = DeviceMove(
            id = "m",
            from = null,
            to = MoveEnd("kitchen", "Kitchen"),
            songId = "s",
            title = "Low Tide",
            playing = true,
            positionMs = 0uL,
            askedAtMs = 0uL,
        )
        phone.mode.set(true, inPlace = true).join()
        val question = OfflineQuestion("Kitchen", requested = false, unanswered = false, copying = true, inPlace = true)
        assertEquals(question, phone.state.offlineQuestion)
        assertEquals("nothing is written before the answer", emptyList<Boolean>(), phone.written)

        phone.mode.closeQuestion()
        assertNull(phone.state.offlineQuestion)
        assertFalse(phone.offline)

        phone.mode.set(true, inPlace = true)
        phone.mode.agree()?.join()
        assertNull(phone.state.offlineQuestion)
        assertTrue(phone.offline)
    }

    @Test
    fun aRequestIsTheServersOnlyOnceItHasIt() = check(offline = false) { phone ->
        fun question() = OfflineQuestion.of(phone.state, null, false)
        assertNull(question())
        phone.state = phone.state.copy(trackAcquireStates = mapOf("a" to song(accepted = false)))
        assertEquals(false to true, question()?.let { it.requested to it.unanswered })
        phone.state = phone.state.copy(trackAcquireStates = mapOf("a" to song(true), "b" to song(false)))
        assertEquals(true to true, question()?.let { it.requested to it.unanswered })
        phone.state = phone.state.copy(
            trackAcquireStates = emptyMap(),
            sharedBatch = phone.state.sharedBatch.copy(indexingPollActive = true),
        )
        assertEquals(true to false, question()?.let { it.requested to it.unanswered })
    }

    private fun bootstrap() = FfiClientBootstrap(
        userId = "user-1",
        username = "alice",
        isAdmin = false,
        navidrome = null,
        promoteThreshold = 3u,
        autoDeleteEnabled = false,
        discoveryEnabled = false,
        scrobbleDiscoveryPreviews = null,
        scrobbleDiscoveryGeneration = null,
        locale = null,
    )

    private suspend fun TestScope.offlineApp(core: ConnectRemoteControlTest.StubCoreClient): MainViewModel {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        vm.coreClientProvider = { core }
        vm.ioDispatcher = dispatcher
        vm.setOfflineOnlyPrefAction = {}
        models.started(vm)
        runCurrent()
        vm.setOfflineOnly(true).join()
        assertTrue(vm.uiState.value.config.offlineOnly)
        assertNull("the pair in the header says it", vm.uiState.value.notice)
        return vm
    }

    @Test
    fun theAppSaysBackOnlineWhenTheServerAnswers() = runTest(dispatcher) {
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        val vm = offlineApp(core)
        val server = CompletableDeferred<FfiClientBootstrap?>()
        core.fetchBootstrapHandler = { server.await() }
        val going = vm.setOfflineOnly(false)
        runCurrent()
        assertFalse(vm.uiState.value.config.offlineOnly)
        assertTrue(vm.uiState.value.offlineChange?.goingOnline == true)
        assertNull(vm.uiState.value.notice)
        server.complete(bootstrap())
        going.join()
        assertEquals("Back online", vm.uiState.value.notice?.message)
        assertNull(vm.uiState.value.offlineChange)
    }

    @Test
    fun aSilentServerIsNotCalledOnline() = runTest(dispatcher) {
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        val vm = offlineApp(core)
        val asked = CompletableDeferred<Unit>()
        core.fetchBootstrapHandler = {
            asked.complete(Unit)
            awaitCancellation()
        }
        vm.setOfflineOnly(false)
        // What is stored is read first, and not in the time of the test.
        asked.await()
        assertTrue(vm.uiState.value.offlineChange?.goingOnline == true)
        advanceTimeBy(10_500L)
        runCurrent()
        assertNotNull(vm.uiState.value.notice)
        assertTrue(vm.uiState.value.notice?.isError == true)
        assertFalse(vm.uiState.value.config.offlineOnly)
        assertNull(vm.uiState.value.offlineChange)
    }

    @Test
    fun aRefusedRenewalIsNoLostConnection() = runTest(dispatcher) {
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        val vm = offlineApp(core)
        core.fetchBootstrapHandler = { throw org.soulbeet.media.SessionSignInRequired() }
        vm.setOfflineOnly(false).join()
        assertNull(vm.uiState.value.notice)
        assertNull(vm.uiState.value.offlineChange)
    }

    @Test
    fun aRefusedSignInIsNoLostConnection() = runTest(dispatcher) {
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        val vm = offlineApp(core)
        core.fetchBootstrapHandler = { throw FfiException.ServerHttp(401.toUShort(), "") }
        vm.setOfflineOnly(false).join()
        assertNull(vm.uiState.value.notice)
        assertNull(vm.uiState.value.offlineChange)
    }
}
