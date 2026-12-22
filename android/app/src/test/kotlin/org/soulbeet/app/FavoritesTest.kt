package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.HeartRefusal
import org.soulbeet.core.RefusedHeart
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en", application = Application::class)
class FavoritesTest {
    private val dispatcher = StandardTestDispatcher()
    private val store = ViewModelStore()
    private val songs = listOf("a", "b", "c").map { sampleTrack(it, "Song $it", "Artist").copy(starred = true) }

    private inner class Core(val stub: ConnectRemoteControlTest.StubCoreClient) : CoreClient by stub {
        var starred: suspend () -> List<FfiTrack> = { songs }
        var save: suspend () -> Unit = {}
        val refused = mutableListOf<RefusedHeart>()

        override suspend fun listStarredTracks() = starred()
        override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long {
            save()
            return stub.enqueueMutation(mutation)
        }
        override suspend fun takeRefusedHearts() = refused.toList().also { refused.clear() }
    }

    private val core = Core(ConnectRemoteControlTest.StubCoreClient(songs.associateBy { it.id }))

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() {
        store.clear()
        Dispatchers.resetMain()
    }

    private suspend fun viewModel(): MainViewModel {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
        vm.ioDispatcher = dispatcher
        vm.coreClientProvider = { core }
        vm.uiState.first { !it.isBooting }
        vm.refreshLibrarySnapshot()
        return vm
    }

    private val MainViewModel.hearts get() = uiState.value.starredTracks.map { it.id }

    @Test
    fun aListThatWasReadBeforeThePressDoesNotBringTheSongBack() = runTest(dispatcher) {
        val vm = viewModel()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        val (old, saved) = CompletableDeferred<Unit>() to CompletableDeferred<Unit>()
        core.starred = { old.await(); songs }
        core.save = { saved.await() }
        launch { vm.refreshLibrarySnapshot() }
        runCurrent()
        vm.toggleStarTrack("b", currentlyStarred = true)
        assertEquals("at once", listOf("a", "c"), vm.hearts)
        old.complete(Unit)
        runCurrent()
        assertEquals(listOf("a", "c"), vm.hearts)
        core.starred = { songs.filter { it.id != "b" } }
        saved.complete(Unit)
        runCurrent()
        assertEquals(listOf("a", "c"), vm.hearts)
    }

    @Test
    fun quickPressesAreSavedInTheirOrder() = runTest(dispatcher) {
        val vm = viewModel()
        val slow = ArrayDeque(listOf(CompletableDeferred<Unit>(), CompletableDeferred(Unit), CompletableDeferred(Unit)))
        val first = slow.first()
        core.save = { slow.removeFirst().await() }
        vm.toggleStarTrack("b", currentlyStarred = true)
        vm.toggleStarTrack("b", currentlyStarred = false)
        vm.toggleStarTrack("b", currentlyStarred = true)
        runCurrent()
        assertTrue(core.stub.enqueuedMutations.isEmpty())
        first.complete(Unit)
        runCurrent()
        assertEquals(
            listOf("Unstar", "Star", "Unstar"),
            core.stub.enqueuedMutations.map { it::class.simpleName },
        )
    }

    @Test
    fun aPressThatCannotBeSavedGoesBackToItsPlaceWithTheReason() = runTest(dispatcher) {
        val vm = viewModel()
        core.save = { error("disk full") }
        vm.toggleStarTrack("b", currentlyStarred = true)
        runCurrent()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        assertEquals(
            "Couldn’t remove “Song b” from favorites. It couldn’t be saved on this device.",
            vm.uiState.value.notice?.message,
        )
        assertTrue(vm.uiState.value.notice?.isError == true)
    }

    @Test
    fun aHeartTheServerRefusesGoesBackWithTheReasonOnce() = runTest(dispatcher) {
        val vm = viewModel()
        core.starred = { songs.drop(1) }
        core.refused += RefusedHeart("a", "Song a", starred = true, reason = HeartRefusal.GONE)
        vm.refreshLibrarySnapshot()
        assertEquals(listOf("b", "c"), vm.hearts)
        assertEquals(
            "Couldn’t add “Song a” to favorites. It is no longer in your library.",
            vm.uiState.value.notice?.message,
        )
    }

    @Test
    fun aReadThatFailsKeepsTheSongsAndSaysSo() = runTest(dispatcher) {
        val vm = viewModel()
        assertFalse(vm.uiState.value.favoritesFailed)
        core.starred = { error("locked") }
        vm.refreshLibrarySnapshot()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        assertTrue(vm.uiState.value.favoritesFailed)
        core.starred = { emptyList() }
        vm.refreshLibrarySnapshot()
        assertEquals(NoFavorites.NONE, vm.uiState.value.noFavorites())
    }

    @Test
    fun noSongIsCalledMissingBeforeTheServerSaidSo() {
        val loaded = AppUiState(hasLoadedLibrarySnapshot = true)
        fun why(state: AppUiState = loaded, status: FavoritesStatus) = state.copy(favorites = status).noFavorites()
        val none = FavoritesStatus(linked = true, known = true)
        assertEquals(NoFavorites.LOADING, why(AppUiState(), none))
        assertEquals(NoFavorites.LOADING, why(loaded.copy(isCompletingInitialSync = true), none))
        assertEquals(NoFavorites.LOADING, why(status = FavoritesStatus()))
        assertEquals(NoFavorites.LOADING, why(status = FavoritesStatus(linked = true)))
        assertEquals(NoFavorites.UNLINKED, why(status = FavoritesStatus(linked = false, outdated = true)))
        assertEquals(NoFavorites.FAILED, why(status = none.copy(outdated = true)))
        assertEquals(NoFavorites.NONE, why(status = none))
        val offline = loaded.copy(config = PersistedAppConfig(offlineOnly = true))
        assertEquals(NoFavorites.OFFLINE, why(offline, none))
    }

    @Test
    fun aQueueSavedUnderAnOldNameStillOpensTheFavorites() {
        for (name in listOf("Starred", "Starred Favorites", "Favorites", "Favoriten", "favoris", "Favoritos", " Избранное ")) {
            assertTrue(name, isFavoritesName(name))
        }
        for (name in listOf("", "Favorites of 2026", "Cached")) assertFalse(name, isFavoritesName(name))
    }
}
