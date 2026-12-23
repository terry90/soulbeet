package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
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
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiLibraryStats
import org.soulbeet.core.FfiNavidromeLink
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class FirstSongsTest {
    private val config = PersistedAppConfig(
        serverUrl = "https://music.example.com/",
        authKind = StoredAuthKind.BEARER,
        authToken = "bearer-tok",
        username = "alice",
    )
    private val link = "https://open.spotify.com/playlist/night-walk"
    private val opened = AppUiState(isBooting = false, hasLoadedLibrarySnapshot = true, config = config)

    private fun stats(songs: ULong = 0uL, whole: Boolean = true, navidrome: FfiNavidromeLink? = FfiNavidromeLink.LINKED) =
        FfiLibraryStats(
            trackCount = songs, albumCount = 0uL, artistCount = 0uL, playlistCount = 0uL,
            starredTrackCount = 0uL, pendingDiscoveryCount = 0uL, readWhole = whole, navidrome = navidrome,
        )

    @Test
    fun onlyALibraryThatWasReadWholeCanBeEmpty() {
        val none = opened.copy(libraryStats = stats())
        val unread = opened.copy(libraryStats = stats(whole = false))
        val offline = config.copy(offlineOnly = true)
        val expected = mapOf(
            LibrarySongs.UNASKED to listOf(AppUiState(), AppUiState(isBooting = false, config = config)),
            LibrarySongs.READING to listOf(
                AppUiState(isSyncing = true),
                AppUiState(isCompletingInitialSync = true),
                // The app was closed before the first sync was through, and reads again now.
                unread,
                unread.copy(isSyncing = true),
                opened.copy(isCompletingInitialSync = true),
            ),
            LibrarySongs.UNREAD to listOf(unread.copy(librarySyncFailed = true), opened),
            LibrarySongs.OFFLINE_ONLY to listOf(unread.copy(config = offline), none.copy(config = offline)),
            LibrarySongs.NONE to listOf(
                none,
                none.copy(isSyncing = true),
                none.copy(librarySyncFailed = true),
                opened.copy(libraryStats = stats(whole = false, navidrome = FfiNavidromeLink.NOT_LINKED)),
                opened.copy(libraryStats = stats(whole = false, navidrome = FfiNavidromeLink.NOT_SET_UP)),
            ),
            LibrarySongs.SOME to listOf(
                opened.copy(libraryStats = stats(songs = 1uL, whole = false), isSyncing = true),
                opened.copy(libraryStats = stats(songs = 3uL), config = offline),
            ),
        )
        for ((songs, states) in expected) {
            states.forEachIndexed { at, state -> assertEquals("$songs $at", songs, state.librarySongs) }
        }
    }

    private val asked = mutableListOf<String>()
    private var answer: (String) -> Pair<Int, String> = { 200 to "null" }
    private val client = SoulbeetApiClient(
        OkHttpClient.Builder().addInterceptor(
            Interceptor { chain ->
                val path = chain.request().url.encodedPath
                synchronized(asked) { asked += path }
                val (code, body) = answer(path)
                Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(code).message("")
                    .body(body.toResponseBody("application/json".toMediaType())).build()
            },
        ).build(),
    )
    private val sharing = ShareCaptureController(client)
    private val state = MutableStateFlow(opened)
    private val core = ConnectRemoteControlTest.StubCoreClient(emptyMap())
    private var syncs = 0

    private fun TestScope.guide(): FirstSongsController {
        val dispatcher = StandardTestDispatcher(testScheduler)
        return FirstSongsController(
            this, { dispatcher }, { core }, { client }, state, sharing, sync = { syncs++ },
        )
    }

    @Test
    fun onePressAsksOnceAndWhatWasTypedStaysAfterAFailure() = runTest {
        val guide = guide()
        val reading = CountDownLatch(1)
        answer = {
            reading.await(10, TimeUnit.SECONDS)
            502 to "{}"
        }
        guide.changeLink(" $link ")
        guide.preview()
        testScheduler.runCurrent()
        guide.preview()
        testScheduler.runCurrent()
        assertTrue(sharing.state.value.isResolving)
        reading.countDown()
        val failed = sharing.state.first { it.linkFailure != null }
        assertEquals(listOf("/api/share/resolve"), asked)
        assertTrue(failed.isImport)
        assertEquals(link, failed.rawText)
        assertEquals(" $link ", state.value.firstSongsLink)

        guide.imported("https://www.deezer.com/playlist/1")
        assertEquals(" $link ", state.value.firstSongsLink)
        guide.imported(link)
        assertEquals("", state.value.firstSongsLink)
    }

    @Test
    fun theFolderIsAskedForAndAnotherAccountNeverGetsTheAnswer() = runTest {
        val guide = guide()
        guide.check()
        state.first { it.hasMusicFolder == false }
        answer = { 200 to "\"/music/alice\"" }
        testScheduler.advanceUntilIdle()
        guide.check()
        state.first { it.hasMusicFolder == true }

        testScheduler.advanceUntilIdle()
        val leaving = CountDownLatch(1)
        answer = {
            leaving.await(10, TimeUnit.SECONDS)
            200 to "null"
        }
        guide.check()
        testScheduler.runCurrent()
        state.value = opened.copy(config = config.copy(authToken = "bearer-of-bob"))
        leaving.countDown()
        coroutineContext[kotlinx.coroutines.Job]!!.children.forEach { it.join() }
        assertNull(state.value.hasMusicFolder)
    }

    @Test
    fun anAccountLinkedOnTheWebsiteIsNoticedAndItsSongsAreRead() = runTest {
        state.value = opened.copy(libraryStats = stats(whole = false, navidrome = FfiNavidromeLink.NOT_LINKED))
        core.stats = stats(whole = false, navidrome = FfiNavidromeLink.NOT_LINKED)
        val guide = guide()
        guide.check()
        state.first { it.hasMusicFolder == false }
        assertEquals(0, syncs)
        testScheduler.advanceUntilIdle()

        core.stats = stats(whole = false)
        answer = { 200 to "\"/music/alice\"" }
        guide.check()
        state.first { it.hasMusicFolder == true }
        assertEquals(1, syncs)
        assertEquals(LibrarySongs.READING, state.value.librarySongs)
    }

    @Test
    fun offlineOnlyAsksNothing() = runTest {
        state.value = opened.copy(config = config.copy(offlineOnly = true))
        guide().check()
        testScheduler.advanceUntilIdle()
        assertEquals(emptyList<String>(), asked)
    }

    @Test
    fun theWebsitePageIsBuiltFromTheAddressOfTheServer() = runTest {
        assertEquals("https://music.example.com/settings?tab=account", guide().websiteAddress(FirstSongsSettings.ACCOUNT))
        assertEquals("https://music.example.com/settings?tab=library", guide().websiteAddress(FirstSongsSettings.LIBRARY))
    }

    private val store = ViewModelStore()

    @Before
    fun setUp() = SoulbeetCoreProvider.clear()

    @After
    fun tearDown() {
        store.clear()
        SoulbeetCoreProvider.clear()
        Dispatchers.resetMain()
    }

    @Test
    fun aLibraryOnItsWayIsCalledUnreadOnlyAfterTheReadFailed() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        runTest(dispatcher) {
            val answers = Channel<Boolean>()
            val server = object : CoreClient by core {
                override suspend fun syncNow(forceFull: Boolean): FfiSyncReport {
                    check(answers.receive()) { "Server unavailable" }
                    return FfiSyncReport(false, 0uL, 0uL, 0uL, 0uL, 0uL, 0uL, emptyList())
                }
            }
            val app = ApplicationProvider.getApplicationContext<Application>()
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            vm.ioDispatcher = dispatcher
            vm.coreClientProvider = { server }
            vm.uiState.first { !it.isBooting }
            SoulbeetCoreProvider.install(server)
            core.stats = stats(whole = false)
            vm.updateUiStateForTest { opened.copy(libraryStats = stats(whole = false)) }

            vm.onDomainChanged("library", 1uL, null)
            assertEquals("before the first request", LibrarySongs.READING, vm.uiState.value.librarySongs)
            advanceTimeBy(1_000)
            assertEquals(LibrarySongs.READING, vm.uiState.value.librarySongs)
            answers.send(false)
            runCurrent()
            assertEquals(LibrarySongs.UNREAD, vm.uiState.value.librarySongs)

            vm.onDomainChanged("library", 2uL, null)
            assertEquals("it tries again", LibrarySongs.READING, vm.uiState.value.librarySongs)
            advanceTimeBy(1_000)
            core.stats = stats()
            answers.send(true)
            vm.refreshLibrarySnapshot()
            assertEquals(LibrarySongs.NONE, vm.uiState.value.librarySongs)
        }
    }

    @Test
    fun aRefreshCountsTheSongsAndSigningOutForgetsWhatWasTyped() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        runTest(dispatcher) {
            val app = ApplicationProvider.getApplicationContext<Application>()
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            vm.ioDispatcher = dispatcher
            vm.coreClientProvider = { core }
            vm.uiState.first { !it.isBooting }
            core.stats = stats(songs = 12uL)
            vm.refreshLibrarySnapshot()
            assertEquals(LibrarySongs.SOME, vm.uiState.value.librarySongs)
            core.stats = null
            vm.refreshLibrarySnapshot()
            assertEquals(LibrarySongs.UNREAD, vm.uiState.value.librarySongs)

            vm.firstSongs.changeLink(link)
            assertEquals(link, vm.uiState.value.firstSongsLink)
            vm.disconnectSession()
            vm.uiState.first { !it.hasLoadedLibrarySnapshot }
            assertEquals("", vm.uiState.value.firstSongsLink)
            assertNull(vm.uiState.value.libraryStats)
        }
    }
}
