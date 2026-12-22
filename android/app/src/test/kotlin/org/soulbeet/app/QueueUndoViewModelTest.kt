package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.UndoMessage

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class QueueUndoViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val cuts = FakeQueueCuts()
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private val store = ViewModelStore()
    private lateinit var vm: MainViewModel

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
        val app = ApplicationProvider.getApplicationContext<Application>()
        vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
        vm.coreClientProvider = { core }
        vm.ioDispatcher = dispatcher
        vm.queueCuts = cuts
    }

    @After
    fun tearDown() {
        // What an ended Undo sends runs on another thread and would still wake the view model.
        store.clear()
        Dispatchers.resetMain()
    }

    private fun TestScope.playing(state: AppUiState) {
        runCurrent()
        vm.updateUiStateForTest { state.copy(config = it.config) }
        cuts.queue = state.playback.queueTrackIds
    }

    private val notice get() = vm.uiState.value.undoNotice

    @Test
    fun aRemovedSongIsNamedAndReturnsWithoutTellingTheServer() = runTest(dispatcher) {
        playing(queueState(listOf("Lantern", "Frame", "Wisteria"), playing = 0))
        vm.removeQueueItemAt(1)
        runCurrent()
        assertEquals(listOf(1 to "frame"), cuts.entries)
        assertEquals(UndoMessage.Text(R.string.player_removed_song, "Frame"), notice?.message)

        val key = checkNotNull(notice).key
        vm.undo(key)
        vm.undo(key)
        runCurrent()
        assertEquals(listOf(key), cuts.restored)
        assertNull(notice)
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun olderRemovalsWaitBehindTheNewestOne() = runTest(dispatcher) {
        playing(queueState(listOf("Lantern", "Frame", "Wisteria"), playing = 0))
        vm.removeQueueItemAt(1)
        playing(queueState(listOf("Lantern", "Wisteria"), playing = 0))
        vm.removeQueueItemAt(1)
        runCurrent()
        val newest = checkNotNull(notice)
        assertEquals(UndoMessage.Text(R.string.player_removed_song, "Wisteria"), newest.message)
        vm.undo(newest.key)
        runCurrent()
        assertEquals(UndoMessage.Text(R.string.player_removed_song, "Frame"), notice?.message)
        assertTrue(cuts.forgotten.isEmpty())
    }

    @Test
    fun aSecondTapBeforeTheListFollowsSaysNothing() = runTest(dispatcher) {
        playing(queueState(listOf("Lantern", "Frame", "Wisteria"), playing = 0))
        vm.removeQueueItemAt(1)
        vm.removeQueueItemAt(1)
        vm.removeQueueItemAt(2)
        runCurrent()
        assertEquals(listOf(1 to "frame"), cuts.entries)
        vm.undo(checkNotNull(notice).key)
        runCurrent()
        assertNull("nothing else left the queue", notice)
    }

    @Test
    fun clearUpNextCountsOnlyWhatFollows() = runTest(dispatcher) {
        playing(queueState(listOf("Opener", "Lantern", "Frame", "Drift"), playing = 1, endless = setOf("Drift")))
        vm.clearUpNext()
        runCurrent()
        assertEquals(1, cuts.clearedUpNext)
        assertEquals(UndoMessage.Count(R.plurals.player_cleared_songs, 2), notice?.message)

        playing(queueState(listOf("Opener", "Lantern"), playing = 1))
        vm.clearUpNext()
        assertEquals(1, cuts.clearedUpNext)
    }

    @Test
    fun undoGoesWhenAnotherQueueTakesOver() = runTest(dispatcher) {
        playing(queueState(listOf("Lantern", "Frame"), playing = 0))
        vm.removeQueueItemAt(1)
        runCurrent()
        assertNotNull(notice)
        cuts.openCuts.value = emptySet()
        runCurrent()
        assertNull(notice)
        assertTrue(cuts.restored.isEmpty() && cuts.forgotten.isEmpty())
    }

    @Test
    fun theQueueIsSavedInTheOrderItPlaysAndAFailureKeepsTheDialog() = runTest(dispatcher) {
        playing(queueState(listOf("Lantern", "Frame", "Wisteria"), playing = 2, shuffleOrder = listOf(2, 0, 1)))
        vm.updateUiStateForTest {
            it.copy(
                config = it.config.copy(
                    serverUrl = "https://music.example",
                    authKind = StoredAuthKind.BEARER,
                    authToken = "token",
                    offlineOnly = false,
                ),
            )
        }
        val asked = mutableListOf<Pair<String, List<String>>>()
        var answer = Result.failure<String>(IOException("Failed to connect to /10.1.2.3:9765"))
        vm.createPlaylistRequest = { _, name, ids -> asked += name to ids; answer }

        vm.startSavingQueue()
        // The queue may change while the name is typed.
        vm.updateUiStateForTest { it.copy(queueTracks = it.queueTracks.take(1)) }
        vm.saveQueue(" Evening ")
        vm.saveQueue("Evening")
        runCurrent()
        assertEquals(listOf("Evening" to listOf("wisteria", "lantern", "frame")), asked)
        assertEquals(R.string.errors_server_unreachable, vm.uiState.value.saveQueue?.error)
        assertEquals(false, vm.uiState.value.saveQueue?.saving)

        answer = Result.success("Evening")
        vm.saveQueue("Evening")
        runCurrent()
        assertEquals(2, asked.size)
        assertNull(vm.uiState.value.saveQueue)
    }

    @Test
    fun offlineTheDialogSaysWhyItCannotSave() = runTest(dispatcher) {
        playing(queueState(listOf("Lantern"), playing = 0))
        vm.updateUiStateForTest { it.copy(config = it.config.copy(offlineOnly = true)) }
        vm.createPlaylistRequest = { _, _, _ -> error("nothing may be sent") }
        vm.startSavingQueue()
        assertEquals(R.string.playlists_offline_save_hint, vm.uiState.value.saveQueue?.blocked)
        vm.saveQueue("Evening")
        runCurrent()
        vm.closeSaveQueue()
        assertNull(vm.uiState.value.saveQueue)
    }
}
