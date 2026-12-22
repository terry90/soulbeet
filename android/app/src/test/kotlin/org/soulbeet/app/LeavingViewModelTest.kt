package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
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
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaRepository
import java.io.IOException
import java.util.concurrent.CopyOnWriteArrayList

/** What happens to removals that can still be undone when the app closes or the listener signs out. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en")
class LeavingViewModelTest {
    private val testDispatcher = StandardTestDispatcher()
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val store = ViewModelStore()
    private val asked = CopyOnWriteArrayList<String>()
    private val unheard = CopyOnWriteArrayList<String>()

    @Volatile
    private var reachable = true

    private val signedIn = PersistedAppConfig(
        serverUrl = "https://soulbeet.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "token",
        username = "anna",
    )

    private val api = SoulbeetApiClient(
        OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            if (!reachable) {
                unheard += request.url.encodedPath
                throw IOException("unreachable")
            }
            asked += request.url.encodedPath
            Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(200)
                .message("OK")
                .body("""{"can_delete":true}""".toResponseBody("application/json".toMediaType()))
                .build()
        }.build(),
    )

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
        SoulbeetCoreProvider.clear()
    }

    @After
    fun tearDown() {
        store.clear()
        runBlocking { AppPreferencesStore(app).clearSession() }
        SoulbeetMediaRepository.shared.setPendingDropTrackIds(emptySet())
        SoulbeetCoreProvider.clear()
        Dispatchers.resetMain()
    }

    private suspend fun start(
        account: PersistedAppConfig = signedIn,
    ): Pair<MainViewModel, ConnectRemoteControlTest.StubCoreClient> {
        val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        vm.queueCuts = FakeQueueCuts()
        vm.apiClient = api
        // The startup snapshot runs on real Dispatchers.IO, outside the test scheduler.
        vm.uiState.first { !it.isBooting }
        // The stored settings arrive on a thread of their own and would replace the account. They
        // outlive a test, so only a value that was never there before shows that they are in.
        val mark = System.nanoTime()
        AppPreferencesStore(app).setCacheMaxAudioBytes(mark)
        vm.uiState.first { it.config.cacheMaxAudioBytes == mark }
        vm.updateUiStateForTest { it.copy(config = account) }
        return vm to core
    }

    private fun TestScope.dropAndDelete(vm: MainViewModel) {
        vm.dropDiscoveryTrackWithUndo("s1", "Moth Lantern", "d1")
        vm.confirmGuardedRemoval(
            DeleteGuardPreviewUi(
                songId = "s2",
                trackTitle = "Slow Harbour",
                trackArtist = "Artist",
                isPendingDiscovery = false,
                discoveryTrackId = null,
                canDelete = true,
                soleOwner = true,
                otherListeners = emptyList(),
                ownPlaylists = emptyList(),
                blockReason = null,
            ),
        )
        runCurrent()
        advanceTimeBy(1_000)
    }

    private suspend fun waitUntil(done: () -> Boolean) = withContext(Dispatchers.IO) {
        assertNotNull("waited in vain", withTimeoutOrNull(5_000) { while (!done()) delay(10) })
    }

    @Test
    fun closingTheAppSendsWhatIsOpenAndLeavesNothingBehind() = runTest(testDispatcher) {
        val (vm, core) = start()
        dropAndDelete(vm)
        assertEquals(emptyList<String>(), asked.filter { "curation" in it })
        store.clear()
        waitUntil { asked.count { it == "/api/curation/drop" } == 2 && core.deletedTrackIds.size == 2 }
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)

        val (next, nextCore) = start()
        next.settleWaitingRemovals(signedIn)
        runCurrent()
        assertEquals(emptyList<FfiOutboxMutation>(), nextCore.enqueuedMutations)
        assertNull(next.uiState.value.notice)
    }

    @Test
    fun theNextStartSendsTheDropAndOnlyTellsAboutTheDeletion() = runTest(testDispatcher) {
        reachable = false
        val (vm, _) = start()
        dropAndDelete(vm)
        store.clear()
        waitUntil { unheard.count { it == "/api/curation/drop" } == 2 }

        val (other, otherCore) = start(signedIn.copy(username = "ben"))
        reachable = true
        other.settleWaitingRemovals(signedIn.copy(username = "ben"))
        assertEquals("another account takes nothing up", emptyList<FfiOutboxMutation>(), otherCore.enqueuedMutations)
        assertNull(other.uiState.value.notice)
        store.clear()

        val (next, core) = start()
        next.settleWaitingRemovals(signedIn)
        runCurrent()
        assertEquals("s1", (core.enqueuedMutations.single() as FfiOutboxMutation.Drop).songId)
        assertEquals("“Slow Harbour” wasn’t deleted", next.uiState.value.notice?.message)
        assertTrue("a deletion is never carried out later", asked.none { it == "/api/curation/drop" })

        next.dismissNotice()
        next.settleWaitingRemovals(signedIn)
        assertEquals(1, core.enqueuedMutations.size)
        assertNull("told once", next.uiState.value.notice)
    }

    @Test
    fun undoTakesTheWaitingDropBack() = runTest(testDispatcher) {
        val (vm, core) = start()
        dropAndDelete(vm)
        vm.undo("removal:s1")
        vm.undo("removal:s2")
        store.clear()
        val (next, nextCore) = start()
        next.settleWaitingRemovals(signedIn)
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations + nextCore.enqueuedMutations)
        assertTrue(asked.none { it == "/api/curation/drop" })
    }

    @Test
    fun signingOutSendsWhatIsOpenWhileTheSignInCounts() = runTest(testDispatcher) {
        val (vm, core) = start()
        dropAndDelete(vm)
        vm.disconnectSession()
        vm.disconnectSessionJob?.join()
        assertEquals(
            listOf("/api/curation/drop", "/api/curation/drop", "/api/auth/logout"),
            asked.filter { "curation" in it || "logout" in it },
        )
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
        assertNull(vm.uiState.value.undoNotice)
        assertNull(vm.uiState.value.notice)
        advanceTimeBy(20_000)
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
    }

    @Test
    fun signingOutWithoutAConnectionGivesUpAndSaysSo() = runTest(testDispatcher) {
        reachable = false
        val (vm, core) = start()
        dropAndDelete(vm)
        vm.disconnectSession()
        vm.disconnectSessionJob?.join()
        assertEquals("2 songs weren’t removed", vm.uiState.value.notice?.message)
        reachable = true
        advanceTimeBy(20_000)
        vm.settleWaitingRemovals(signedIn)
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
        assertTrue(asked.none { "curation" in it })
    }
}
