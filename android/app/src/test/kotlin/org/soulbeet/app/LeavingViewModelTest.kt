package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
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
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.DeletionRefusal
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxRow
import org.soulbeet.core.RefusedDeletion
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaRepository
import java.io.IOException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicBoolean

/** What happens to removals that can still be undone when the app closes or the listener signs out. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en")
class LeavingViewModelTest {
    private val testDispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(testDispatcher)
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val store = ViewModelStore()
    private val asked = CopyOnWriteArrayList<String>()
    private val unheard = CopyOnWriteArrayList<String>()

    @Volatile
    private var reachable = true

    /** The server no longer has the songs. */
    @Volatile
    private var songsAreGone = false

    @Volatile
    private var answersGetLost = false

    /** Every request about [heldSong] waits for it, or every request at all. */
    @Volatile
    private var held = CountDownLatch(0)

    @Volatile
    private var heldSong = ""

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
            if (request.url.encodedPath.endsWith(heldSong)) held.await()
            val isDeletion = request.url.encodedPath == "/api/curation/drop"
            if (answersGetLost && isDeletion) throw IOException("the answer got lost")
            Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(if (songsAreGone) 409 else 200)
                .message("OK")
                .body((if (songsAreGone) UNKNOWN_SONG else """{"can_delete":true}""").toResponseBody("application/json".toMediaType()))
                .build()
        }.build(),
    )

    @Before
    fun setUp() {
        SoulbeetCoreProvider.clear()
    }

    @After
    fun tearDown() {
        store.clear()
        runBlocking { AppPreferencesStore(app).clearSession() }
        SoulbeetMediaRepository.shared.setPendingDropTrackIds(emptySet())
        SoulbeetCoreProvider.clear()
    }

    /** Keeps what the outbox took until [answer] comes. */
    private class SlowCore(private val core: ConnectRemoteControlTest.StubCoreClient) : CoreClient by core {
        val answer = CompletableDeferred<Unit>()

        /** The server says no, which the core tells once. */
        val refuses = AtomicBoolean(false)
        override suspend fun takeRefusedDeletions() =
            if (refuses.getAndSet(false)) {
                listOf(RefusedDeletion("s2", "Slow Harbour", DeletionRefusal.REFUSED))
            } else {
                emptyList()
            }
        override suspend fun drainOutbox(): FfiDrainReport {
            answer.await()
            return core.drainOutbox()
        }
        override suspend fun drainOutboxLast() = answer.await()
        override suspend fun pendingOutbox() = core.enqueuedMutations.filterNot { answer.isCompleted }.mapIndexed { at, change ->
            val (kind, songId) = when (change) {
                is FfiOutboxMutation.Drop -> "drop" to change.songId
                is FfiOutboxMutation.Star -> "star" to change.songId
                is FfiOutboxMutation.Rate -> "rate" to change.songId
                else -> error("not expected here")
            }
            FfiOutboxRow(at.toLong(), "$at", kind, songId, "{}", 0L, 0L, null, 0L, false)
        }
    }

    private suspend fun start(
        account: PersistedAppConfig = signedIn,
        wrap: (ConnectRemoteControlTest.StubCoreClient) -> CoreClient = { it },
    ): Pair<MainViewModel, ConnectRemoteControlTest.StubCoreClient> {
        val vm = models.own(
            ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java],
        )
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        val client = wrap(core)
        vm.coreClientProvider = { client }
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
        delete(vm)
        runCurrent()
        advanceTimeBy(1_000)
    }

    private fun delete(vm: MainViewModel, songId: String = "s2", title: String = "Slow Harbour") {
        vm.confirmGuardedRemoval(
            DeleteGuardPreviewUi(
                songId = songId,
                trackTitle = title,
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
    fun aDropWaitsWhenOfflineOnlyIsSwitchedOnBeforeTheAppCloses() = runTest(testDispatcher) {
        for (isSaved in listOf(true, false)) {
            asked.clear()
            val saved = CompletableDeferred<Unit>()
            val (vm, _) = start()
            vm.setOfflineOnlyPrefAction = { saved.await() }
            if (isSaved) saved.complete(Unit)
            vm.dropDiscoveryTrackWithUndo("s1", "Moth Lantern", "d1")
            runCurrent()
            vm.setOfflineOnly(true)
            runCurrent()
            assertEquals(isSaved, vm.uiState.value.config.offlineOnly)
            store.clear()
            saved.complete(Unit)

            val (next, core) = start()
            next.settleWaitingRemovals(signedIn)
            runCurrent()
            assertEquals("saved: $isSaved", emptyList<String>(), asked.filter { "curation" in it })
            assertEquals("s1", (core.enqueuedMutations.single() as FfiOutboxMutation.Drop).songId)
            store.clear()
        }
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
    fun signingOutWithoutAnAnswerKeepsTheDeletionForTheNextSignIn() = runTest(testDispatcher) {
        reachable = false
        val (vm, core) = start()
        dropAndDelete(vm)
        vm.disconnectSession()
        vm.disconnectSessionJob?.join()
        assertEquals("the deletion may have arrived", "1 change wasn’t saved", vm.uiState.value.notice?.message)
        reachable = true
        advanceTimeBy(20_000)
        vm.dismissNotice()
        vm.settleWaitingRemovals(signedIn.copy(username = "ben"))
        assertNull(vm.uiState.value.notice)
        vm.settleWaitingRemovals(signedIn)
        assertEquals("“Slow Harbour” wasn’t deleted", vm.uiState.value.notice?.message)
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
        assertTrue(asked.none { it == "/api/curation/drop" })
    }

    /** The five seconds of a deletion are over, and the server takes its time with it. */
    private suspend fun TestScope.deleteSlowly(): Pair<MainViewModel, SlowCore> {
        lateinit var slow: SlowCore
        val (vm, core) = start { SlowCore(it).also { made -> slow = made } }
        delete(vm)
        advanceTimeBy(5_100)
        waitUntil { core.enqueuedMutations.size == 1 }
        return vm to slow
    }

    @Test
    fun aDeletionOnItsWayIsNeverCalledLost() = runTest(testDispatcher) {
        val (_, slow) = deleteSlowly()
        store.clear()
        val (next, _) = start { slow }
        next.settleWaitingRemovals(signedIn)
        runCurrent()
        assertNull("the outbox still has it", next.uiState.value.notice)

        slow.answer.complete(Unit)
        songsAreGone = true
        next.settleWaitingRemovals(signedIn)
        runCurrent()
        assertNull("the server took it", next.uiState.value.notice)
    }

    /** The core gives up the deletions of an earlier run, so the next one starts without them. */
    private suspend fun TestScope.startAgainAfterADeletionWithoutConnection(): MainViewModel {
        reachable = false
        deleteSlowly()
        store.clear()
        val (next, core) = start {
            object : CoreClient by it {
                override suspend fun listStarredTracks() = listOf(sampleTrack("s2", "Slow Harbour", "Artist"))
            }
        }
        next.settleWaitingRemovals(signedIn)
        assertNull("nobody can tell yet", next.uiState.value.notice)
        reachable = true
        next.settleWaitingRemovals(signedIn)
        runCurrent()
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
        assertTrue("a deletion never goes out later", asked.none { it == "/api/curation/drop" })
        return next
    }

    @Test
    fun aDeletionTheOutboxGaveUpIsToldOnceAtTheNextStart() = runTest(testDispatcher) {
        val next = startAgainAfterADeletionWithoutConnection()
        assertEquals("“Slow Harbour” wasn’t deleted", next.uiState.value.notice?.message)
        next.dismissNotice()
        next.settleWaitingRemovals(signedIn)
        next.refreshLibrarySnapshot()
        assertNull("told once", next.uiState.value.notice)
        assertEquals(listOf("s2"), next.uiState.value.starredTracks.map { it.id })
    }

    @Test
    fun nothingIsSaidOfADeletionWhoseAnswerGotLost() = runTest(testDispatcher) {
        songsAreGone = true
        val next = startAgainAfterADeletionWithoutConnection()
        assertNull(next.uiState.value.notice)
    }

    @Test
    fun aRefusalAfterTheScreenHasClosedIsToldByTheNextOne() = runTest(testDispatcher) {
        val (vm, slow) = deleteSlowly()
        store.clear()
        slow.refuses.set(true)
        slow.answer.complete(Unit)
        waitUntil { vm.uiState.value.removals.isEmpty() }
        assertTrue("a closed screen takes nothing", slow.refuses.get())
        SoulbeetApplication.setForegroundForTesting(false)
        val (next, _) = start { slow }
        next.refreshLibrarySnapshot()
        assertNull("nobody sees it yet", next.uiState.value.notice)
        SoulbeetApplication.setForegroundForTesting(true)
        runCurrent()
        assertEquals(
            "Not deleted. Your server didn’t accept the change. (Slow Harbour)",
            next.uiState.value.notice?.message,
        )
        next.dismissNotice()
        next.settleWaitingRemovals(signedIn)
        assertNull("told once", next.uiState.value.notice)
    }

    @Test
    fun aSyncThatIsCutOffBetweenTwoQuestionsForgetsNothing() = runTest(testDispatcher) {
        reachable = false
        val (vm, _) = start()
        delete(vm)
        delete(vm, "s3", "Night Ferry")
        store.clear()
        waitUntil { unheard.count { it == "/api/curation/drop" } == 2 }
        reachable = true
        heldSong = "s3"
        held = CountDownLatch(1)
        val (next, _) = start()
        val settling = launch { next.settleWaitingRemovals(signedIn) }
        waitUntil { asked.any { it.endsWith("s3") } }
        settling.cancel()
        held.countDown()
        settling.join()
        assertNull(next.uiState.value.notice)
        next.settleWaitingRemovals(signedIn)
        assertEquals("2 songs weren’t removed", next.uiState.value.notice?.message)
    }

    @Test
    fun theNextScreenWaitsForWhatTheLastOneSends() = runTest(testDispatcher) {
        held = CountDownLatch(1)
        val (vm, _) = start()
        dropAndDelete(vm)
        store.clear()
        waitUntil { asked.count { it == "/api/curation/drop" } == 2 }
        val (next, core) = start()
        val settled = launch { next.settleWaitingRemovals(signedIn) }
        runCurrent()
        held.countDown()
        settled.join()
        runCurrent()
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
        assertNull(next.uiState.value.notice)
        assertEquals("once", 2, asked.count { it == "/api/curation/drop" })
    }

    @Test
    fun signingOutWaitsForADeletionOnItsWay() = runTest(testDispatcher) {
        val (vm, slow) = deleteSlowly()
        vm.disconnectSession()
        runCurrent()
        slow.answer.complete(Unit)
        vm.disconnectSessionJob?.join()
        assertNull(vm.uiState.value.notice)
    }

    @Test
    fun signingOutCountsEveryChangeOnce() = runTest(testDispatcher) {
        val (vm, slow) = deleteSlowly()
        slow.enqueueMutation(FfiOutboxMutation.Star("s8", null))
        slow.enqueueMutation(FfiOutboxMutation.Rate("s9", 4u, null))
        vm.ioDispatcher = Dispatchers.IO
        vm.disconnectSession()
        vm.disconnectSessionJob?.join()
        assertEquals("3 changes weren’t saved", vm.uiState.value.notice?.message)
    }

    @Test
    fun signingOutStaysSilentAboutADeletionThatArrived() = runTest(testDispatcher) {
        answersGetLost = true
        songsAreGone = true
        val (vm, _) = start()
        delete(vm)
        runCurrent()
        vm.ioDispatcher = Dispatchers.IO
        vm.disconnectSession()
        vm.disconnectSessionJob?.join()
        assertTrue(asked.any { it == "/api/curation/drop" })
        assertNull(vm.uiState.value.notice)
    }

    private companion object {
        const val UNKNOWN_SONG =
            """{"code":409,"data":{"ServerError":{"code":409,"details":{"code":"unknown_handle"}}}}"""
    }
}
