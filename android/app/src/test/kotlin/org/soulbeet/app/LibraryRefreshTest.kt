package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.core.FfiTrackPage
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class LibraryRefreshTest {
    private val dispatcher = StandardTestDispatcher()
    private val store = ViewModelStore()

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
        SoulbeetCoreProvider.clear()
    }

    @After
    fun tearDown() {
        store.clear()
        SoulbeetCoreProvider.clear()
        Dispatchers.resetMain()
    }

    private suspend fun viewModel(): MainViewModel {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
        vm.ioDispatcher = dispatcher
        vm.uiState.first { !it.isBooting }
        return vm
    }

    @Test
    fun shortMediaDeadlineDoesNotCancelTheApplicationUpgrade() = runTest(dispatcher) {
        val core = ConnectRemoteControlTest.StubCoreClient(emptyMap())
        var opens = 0
        SoulbeetCoreProvider.registerInitializer {
            opens++
            delay(6_000)
            core
        }
        val app = async { SoulbeetCoreProvider.initializeOrNull() }
        runCurrent()
        assertNull(SoulbeetCoreProvider.awaitOrNull(1_000))
        assertSame(core, app.await())
        assertSame(core, SoulbeetCoreProvider.getOrNull())
        assertEquals(1, opens)
    }

    @Test
    fun failedOpenCanRetryAndShowSavedTracksEvenIfTheServerIsDown() = runTest(dispatcher) {
        val vm = viewModel()
        val track = sampleTrack("saved", "Song", "Artist")
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(mapOf(track.id to track)) {
            override suspend fun listTracks(
                query: String?, sort: FfiTrackSort, ascending: Boolean, offlineOnly: Boolean,
                starredOnly: Boolean, limit: UInt, offset: UInt,
            ) = FfiTrackPage(listOf(track), 1uL)

            override suspend fun syncNow(forceFull: Boolean): FfiSyncReport = error("Server unavailable")
        }
        var opens = 0
        SoulbeetCoreProvider.registerInitializer { if (++opens == 1) null else core }
        vm.setLibraryCategory(LibraryCategory.TRACKS)
        runCurrent()
        assertTrue(vm.uiState.value.libraryOpenFailed)
        vm.triggerManualSync()
        runCurrent()
        assertTrue(vm.uiState.value.libraryOpenFailed)
        assertFalse(vm.uiState.value.hasLoadedLibrarySnapshot)
        assertFalse(vm.uiState.value.isSyncing)
        vm.triggerManualSync()
        runCurrent()
        val state = vm.uiState.value
        assertEquals(2, opens)
        assertFalse(state.libraryOpenFailed)
        assertTrue(state.hasLoadedLibrarySnapshot)
        assertEquals(1L, state.libraryTracksTotal)
        assertEquals(listOf(track), state.libraryTracks)
        assertTrue(state.notice?.isError == true)
        assertEquals(vm.getApplication<Application>().getString(R.string.android_library_refresh_failed), state.notice?.message)
        assertFalse(state.isSyncing)
    }

    @Test
    fun repeatedPullsShareOneSyncAndAlwaysReleaseTheIndicator() = runTest(dispatcher) {
        val vm = viewModel()
        val finish = CompletableDeferred<Unit>()
        var calls = 0
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
            override suspend fun syncNow(forceFull: Boolean): FfiSyncReport {
                calls++
                finish.await()
                return FfiSyncReport(false, 0uL, 0uL, 0uL, 0uL, 0uL, 0uL, emptyList())
            }
        }
        SoulbeetCoreProvider.install(core)
        vm.triggerManualSync()
        vm.triggerManualSync()
        runCurrent()
        assertTrue(vm.uiState.value.isSyncing)
        assertEquals(1, calls)
        finish.complete(Unit)
        runCurrent()
        assertFalse(vm.uiState.value.isSyncing)
        assertTrue(vm.uiState.value.hasLoadedLibrarySnapshot)
        assertEquals(
            vm.getApplication<Application>().getString(R.string.android_library_refresh_done),
            vm.uiState.value.notice?.message,
        )
    }
}
