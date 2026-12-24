package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.core.FfiTrackPage
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider

/** What plays when the Tracks list, another part of the app and another device meet. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class LibraryTracksPlaybackTest {
    private val dispatcher = StandardTestDispatcher()
    private val store = ViewModelStore()
    private val songs = listOf("kiln", "moth", "salt", "wren").map { sampleTrack(it, "Song $it", "Marrow Choir") }
    private val sent = LinkedBlockingQueue<FfiConnectCommand>()
    private var serverIsAway = false
    private var serverAnswers = CompletableDeferred(Unit)
    private var offline = false

    /** Keeps every page to itself, so a Play All collects until something ends it. */
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        override suspend fun listTracks(
            query: String?, sort: FfiTrackSort, ascending: Boolean, offlineOnly: Boolean,
            starredOnly: Boolean, limit: UInt, offset: UInt,
        ): FfiTrackPage = CompletableDeferred<FfiTrackPage>().await()

        override suspend fun connectSendCommand(targetDeviceId: String, command: FfiConnectCommand) {
            sent += command
        }

        override fun isOfflineOnly() = offline

        override suspend fun syncNow(forceFull: Boolean): FfiSyncReport {
            serverAnswers.await()
            if (serverIsAway) error("Server unavailable")
            return FfiSyncReport(false, 0uL, 0uL, 0uL, 0uL, 0uL, 0uL, emptyList())
        }
    }

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    @Before
    fun setUp() {
        SoulbeetCoreProvider.clear()
        SoulbeetCoreProvider.install(core)
    }

    @After
    fun tearDown() {
        store.clear()
        SoulbeetCoreProvider.clear()
    }

    private suspend fun TestScope.viewModel(): MainViewModel {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val factory = ViewModelProvider.AndroidViewModelFactory(app)
        val vm = models.own(ViewModelProvider(store, factory)[MainViewModel::class.java])
        vm.ioDispatcher = dispatcher
        vm.uiState.first { !it.isBooting }
        runCurrent()
        vm.updateUiStateForTest { state ->
            state.copy(
                libraryCategory = LibraryCategory.TRACKS,
                libraryTracks = songs,
                libraryTracksTotal = 600,
                libraryTracksNextOffset = 4,
                libraryTracksHasMore = true,
                libraryTracksStatus = LibraryTracksStatus(shown = state.libraryTracksQuery),
            )
        }
        return vm
    }

    private fun MainViewModel.controlTheKitchen() {
        val kitchen = FfiConnectDevice("kitchen", "Kitchen", FfiDevicePlatform.WEB, true, 1L, null)
        onConnectStateUpdated(FfiConnectState(true, listOf(kitchen), "kitchen", emptyMap()))
        selectRemoteDeviceToControl("kitchen")
        assertTrue(uiState.value.isRemoteControlling)
    }

    private val MainViewModel.preparing get() = uiState.value.libraryTracksStatus.preparing

    @Test
    fun whateverIsStartedAfterPlayAllStopsIt() = runTest(dispatcher) {
        val vm = viewModel()
        val starts = linkedMapOf<String, suspend () -> Unit>(
            "a song" to { vm.playTrack(songs[0]) },
            "an album" to { vm.playQueue(songs) },
            "a playlist" to { vm.playContainer("playlist:mornings", "Mornings") },
            "a song of the queue" to { vm.playQueueIndex(1) },
            "the next song" to { vm.skipNext() },
            "the song before" to { vm.skipPrevious() },
            "play or pause" to { vm.togglePlayPause() },
            "Offline only" to {
                vm.setOfflineOnly(true).join()
                vm.offlineMode.agree()?.join()
            },
            "the end of the queue" to { vm.clearUpNext() },
        )
        for (whose in listOf("here", "in the kitchen")) {
            if (whose == "in the kitchen") {
                vm.updateUiStateForTest { it.copy(config = it.config.copy(offlineOnly = false)) }
                vm.controlTheKitchen()
                // Clears nothing there.
                starts -= "the end of the queue"
            }
            for ((what, start) in starts) {
                vm.updateUiStateForTest { state ->
                    state.copy(libraryTracksStatus = LibraryTracksStatus(shown = state.libraryTracksQuery))
                }
                vm.libraryTracks.play(LibraryTracksQueue.PLAY_ALL)
                assertEquals("$what $whose", LibraryTracksQueue.PLAY_ALL, vm.preparing)
                start()
                assertNull("$what $whose", vm.preparing)
            }
        }
        // The preferences are the same for every test after this one, and a write left halfway blocks them.
        assertTrue(vm.uiState.value.config.offlineOnly)
        vm.setOfflineOnly(false).join()
    }

    @Test
    fun aSongPlaysOnlyFromAListThatAnswersTheFilter() = runTest(dispatcher) {
        val vm = viewModel()
        vm.controlTheKitchen()
        vm.updateUiStateForTest { it.copy(libraryTrackQuery = "adagio") }
        vm.playLibraryTrack("moth")
        vm.updateUiStateForTest { it.copy(libraryTrackQuery = "") }
        vm.playLibraryTrack("salt")
        runCurrent()
        val command = sent.poll(5, TimeUnit.SECONDS) as FfiConnectCommand.LoadQueue
        assertEquals(songs.map { it.id } to 2u, command.songIds to command.startIndex)
        assertNull(sent.poll(100, TimeUnit.MILLISECONDS))
    }

    @Test
    fun aFailedPullDownSaysSoAboveTheTracksAndOnlyThere() = runTest(dispatcher) {
        val vm = viewModel()
        serverIsAway = true
        vm.triggerManualSync(aboveTracks = true)
        runCurrent()
        assertTrue(vm.uiState.value.libraryTracksStatus.syncFailed)
        assertNull(vm.uiState.value.notice)

        vm.triggerManualSync()
        runCurrent()
        assertTrue("on another screen nobody sees the line", vm.uiState.value.notice?.isError == true)

        serverIsAway = false
        vm.libraryTracks.retry()
        runCurrent()
        assertTrue(!vm.uiState.value.libraryTracksStatus.syncFailed)
    }

    @Test
    fun theLineForgetsAFailureOnlyWhenTheServerIsReallyAsked() = runTest(dispatcher) {
        val vm = viewModel()
        fun failed() = vm.uiState.value.libraryTracksStatus.syncFailed
        serverIsAway = true
        vm.triggerManualSync(aboveTracks = true)
        runCurrent()
        assertTrue(failed())

        vm.updateUiStateForTest { it.copy(isSyncing = true) }
        vm.libraryTracks.retry()
        runCurrent()
        assertTrue("another one is on its way, so nothing starts", failed())
        vm.updateUiStateForTest { it.copy(isSyncing = false) }

        offline = true
        vm.libraryTracks.retry()
        runCurrent()
        assertTrue("nobody asks offline", failed())
        offline = false

        val answer = CompletableDeferred<Unit>()
        serverAnswers = answer
        vm.triggerManualSync()
        runCurrent()
        assertTrue("whoever asks", !failed())
        vm.libraryTracks.retry()
        answer.complete(Unit)
        runCurrent()
        assertTrue("the one that ran got no answer", failed())
    }
}
