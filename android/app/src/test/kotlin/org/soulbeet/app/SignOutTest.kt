package org.soulbeet.app

import android.content.Context
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.fail
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.SignInPlace
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaRepository
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch

/** From the press on Sign out nothing of the account comes back, and the next one starts clean. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en")
class SignOutTest {
    private val dispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)
    private val app = ApplicationProvider.getApplicationContext<SoulbeetApplication>()

    // There is no key store here to encrypt with.
    private val prefs = AppPreferencesStore(app, { it }, { it })
    private val database = File(app.filesDir, "soulbeet_core/client_core.db")
    private val controlled = app.getSharedPreferences("controlled_device", Context.MODE_PRIVATE)
    private val asked = CopyOnWriteArrayList<String>()

    /** Paths whose answer stays back until it is let go. */
    private val held = ConcurrentHashMap<String, CountDownLatch>()

    /** How often music was started on this phone. */
    private var starts = 0

    private val api = SoulbeetApiClient(
        OkHttpClient.Builder().addInterceptor { chain ->
            val path = chain.request().url.encodedPath
            asked += path
            held[path]?.await()
            Response.Builder()
                .request(chain.request()).protocol(Protocol.HTTP_1_1).code(200).message("OK")
                .header("Set-Cookie", "auth_token=session; Path=/")
                .body(LET_IN.toResponseBody("application/json".toMediaType()))
                .build()
        }.build(),
    )

    @Before
    fun setUp() {
        SoulbeetCoreProvider.clear()
        SoulbeetMediaRepository.shared.reset()
    }

    @After
    fun tearDown() {
        held.values.forEach(CountDownLatch::countDown)
        runBlocking { prefs.clearSession() }
        ControlledPlayer.show(null)
        controlled.edit().clear().commit()
        SoulbeetMediaRepository.shared.reset()
        SoulbeetCoreProvider.clear()
    }

    private fun hold(path: String) = CountDownLatch(1).also { held[path] = it }

    private val song = sampleTrack("a", "Moth Lantern", "Hollow Pines")

    private fun core(lookUp: (suspend (List<String>) -> Unit)? = null) =
        ConnectRemoteControlTest.StubCoreClient(listOf("a", "b").associateWith { song.copy(id = it) }, lookUp)

    /** The app of Anna, who is signed in and connected to her other devices. */
    private suspend fun TestScope.start(
        core: CoreClient = core(),
        connect: SoulbeetConnectController = app.connectController,
    ): MainViewModel {
        val vm = models.own(MainViewModel(app, api, prefs, connect))
        vm.ioDispatcher = dispatcher
        vm.phoneQueueChecked = true
        models.started(vm)
        signIn(vm, "anna", core)
        app.mediaBridge.onMusicChosen = { starts++ }
        return vm
    }

    private suspend fun TestScope.signIn(vm: MainViewModel, name: String, core: CoreClient) {
        SoulbeetCoreProvider.install(core)
        prefs.saveSession(SERVER, StoredAuthKind.BEARER, "token", name)
        waitFor("$name to be signed in") { vm.uiState.value.config.username == name }
        vm.connectController.attachCore(core)
        settles()
    }

    /** Services and requests work on real threads. */
    private suspend fun TestScope.waitFor(what: String, isThere: suspend () -> Boolean) {
        val end = System.nanoTime() + 10_000_000_000
        runCurrent()
        while (!isThere()) {
            assertTrue("no sign of $what, asked: $asked", System.nanoTime() < end)
            Thread.sleep(5)
            runCurrent()
        }
    }

    private fun TestScope.settles() = repeat(20) {
        Thread.sleep(5)
        runCurrent()
    }

    private suspend fun TestScope.ends(vm: MainViewModel) {
        waitFor("the end") { vm.disconnectSessionJob?.isCompleted == true }
        settles()
    }

    private fun sends(songId: String, playing: Boolean = true) = FfiConnectEvent.Command(
        "pc", FfiConnectCommand.TransferPlayback("pc", remoteSnapshot(listOf(songId), playing = playing), "move-$songId"),
    )

    private fun studioPlays(songId: String) = FfiConnectState(
        true,
        listOf(FfiConnectDevice("pc", "Studio", FfiDevicePlatform.WEB, true, 1_000L, remoteSnapshot(listOf(songId)))),
        "pc",
        emptyMap(),
    )

    @Test
    fun musicThatArrivesWhileTheServerIsToldNeitherPlaysNorStays() = runTest(dispatcher) {
        val stub = core()
        val core = object : CoreClient by stub {
            override suspend fun disconnectWs() {
                asked += "devices"
            }
        }
        val vm = start(core)
        val room = checkNotNull(stub.capturedEventListener)
        val told = hold(LOGOUT)
        vm.disconnectSession()
        waitFor("the request") { LOGOUT in asked }
        assertTrue("the devices are let go first", asked.indexOf("devices") in 0 until asked.indexOf(LOGOUT))
        room.onConnectEvent(sends("a"))
        settles()
        told.countDown()
        ends(vm)
        assertEquals(0, starts)
        assertEquals(0, stub.getTracksByIdsCalls)
    }

    @Test
    fun aQueueThatIsStillLookedUpNeverPlaysAfterThePress() = runTest(dispatcher) {
        val found = CompletableDeferred<Unit>()
        val lookups = mutableMapOf<List<String>, Job>()
        val stub = core { ids ->
            lookups[ids] = currentCoroutineContext().job
            found.await()
        }
        // The command worker outlives the screen, but both lookups run on the same test clock.
        val bridge = ConnectRemoteControlTest.FakeConnectPlaybackBridge()
        val connect = SoulbeetConnectController(
            appContext = null,
            appScope = backgroundScope,
            playbackBridge = bridge,
            mediaRepository = SoulbeetMediaRepository(),
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { stub },
            coreGetProvider = { stub },
        )
        val vm = start(stub, connect)
        vm.coreClientProvider = { stub }
        val told = hold(LOGOUT)
        connect.enqueueConnectCommand(sends("a").command, "pc")
        runCurrent()
        if (lookups[listOf("a")]?.isActive != true) {
            val errors = org.robolectric.shadows.ShadowLog.getLogsForTag("SoulbeetConnect").mapNotNull { it.throwable }
            fail("Missing queue lookup. Calls: ${stub.getTracksByIdsCalls}, lookups: $lookups, errors: $errors")
        }
        vm.playSongFromStats("b")
        runCurrent()
        assertTrue("the listener's song is being looked up: $lookups", lookups[listOf("b")]?.isActive == true)
        assertTrue("both lookups are still in flight: $lookups", lookups.values.all { it.isActive })
        vm.disconnectSession()
        waitFor("the request") { LOGOUT in asked }
        val cancelled = lookups.values.all { it.isCancelled }
        found.complete(Unit)
        runCurrent()
        told.countDown()
        ends(vm)
        assertTrue("both lookups were cancelled before delivery: $lookups", cancelled)
        assertTrue("sign-out ended both lookups: $lookups", lookups.values.all { it.isCompleted })
        assertTrue("the incoming queue never reached the player", bridge.playQueueCalls.isEmpty())
        assertEquals(0, starts)
    }

    @Test
    fun aDeviceOfTheOldAccountIsNeverControlledByTheNextWhoPlaysAtOnce() = runTest(dispatcher) {
        val stub = core()
        val vm = start(stub)
        val room = checkNotNull(stub.capturedEventListener)
        val told = hold(LOGOUT)
        vm.disconnectSession()
        waitFor("the request") { LOGOUT in asked }
        room.onConnectStateChanged(studioPlays("a"))
        settles()
        assertNull(vm.controlledDeviceId.value)
        told.countDown()
        ends(vm)
        assertNull(ControlledPlayer.current.value)

        val next = core()
        signIn(vm, "ben", next)
        val phone = FfiConnectDevice(vm.uiState.value.config.deviceId, "Phone", FfiDevicePlatform.ANDROID, true, 1_000L, null)
        checkNotNull(next.capturedEventListener)
            .onConnectStateChanged(FfiConnectState(true, listOf(phone), phone.deviceId, emptyMap()))
        settles()
        assertNull(vm.uiState.value.awayDevice)
        vm.dismissNotice()
        vm.playTrack(song)
        assertEquals(1, starts)
        assertNull(vm.uiState.value.notice)
    }

    @Test
    fun theAppIsSignedOutFromThePressAndAlsoEndsItWithoutItsScreen() = runTest(dispatcher) {
        val vm = start()
        database.parentFile!!.mkdirs()
        database.writeText("songs of anna")
        val told = hold(LOGOUT)
        vm.disconnectSession()
        assertFalse(vm.uiState.value.config.isConfigured)
        waitFor("the request") { LOGOUT in asked }
        assertFalse("a process that dies now starts signed out", prefs.getSnapshot().isConfigured)
        ViewModelStore().apply { put("screen", vm) }.clear()
        told.countDown()
        waitFor("the end") { !database.exists() && prefs.getSnapshot().authToken.isEmpty() && prefs.leavingAccount() == null }
    }

    @Test
    fun aSignOutThatTheProcessDidNotOutliveIsFinishedByTheNextStart() = runTest(dispatcher) {
        prefs.saveSession(SERVER, StoredAuthKind.BEARER, "token", "anna")
        prefs.beginSignOut()
        assertFalse(prefs.getSnapshot().isConfigured)
        assertEquals("anna", prefs.leavingAccount()?.username)
        database.parentFile!!.mkdirs()
        database.writeText("songs of anna")
        controlled.edit().putString("id", "pc").putString("name", "Studio").commit()
        app.connectController.goOnWithoutScreen()

        app.finishSignOut { api }.join()
        assertEquals(listOf(LOGOUT), asked)
        assertFalse(database.exists())
        assertEquals(emptyMap<String, Any>(), controlled.all)
        assertNull(prefs.leavingAccount())
        assertEquals("" to "", prefs.getSnapshot().run { username to authToken })

        app.finishSignOut { api }.join()
        assertEquals("once", listOf(LOGOUT), asked)
    }

    @Test
    fun theNextSignInBeginsOnceTheSignOutIsOverAndStays() = runTest(dispatcher) {
        val vm = start()
        prefs.setOfflineOnly(true)
        waitFor("offline mode") { vm.uiState.value.config.offlineOnly }
        var offline = true
        val next = core().apply {
            fetchBootstrapHandler = {
                check(!offline) { "Bootstrap disabled in offline only mode" }
                FfiClientBootstrap(
                    userId = "u", username = "ben", isAdmin = false, navidrome = null, promoteThreshold = 3u,
                    autoDeleteEnabled = false, discoveryEnabled = false, scrobbleDiscoveryPreviews = null,
                    scrobbleDiscoveryGeneration = null, locale = null,
                )
            }
        }
        var opened = 0
        vm.openCoreAction = {
            opened++
            offline = it.offlineOnly
            next.also(SoulbeetCoreProvider::install)
        }
        val told = hold(LOGOUT)
        vm.disconnectSession()
        waitFor("the request") { LOGOUT in asked }
        vm.connectWithPassword(SERVER, "ben", "secret")
        waitFor("the sign-in") { LOGIN in asked }
        settles()
        assertEquals("the library of the old account is still here", 0, opened)
        assertEquals(SignInPlace.PASSWORD, vm.uiState.value.connecting)
        told.countDown()
        waitFor("the next account") { vm.uiState.value.run { failedSignIn != null || (config.username == "ben" && !isCompletingInitialSync) } }
        assertFalse("a new login must be able to fetch bootstrap", offline)
        assertFalse(prefs.getSnapshot().offlineOnly)
        ends(vm)
        assertEquals("ben", prefs.getSnapshot().username)
        assertTrue(prefs.getSnapshot().isConfigured)
        assertEquals("ben", vm.uiState.value.config.username)
    }

    @Test
    fun anAnswerForTheOldAccountIsToldToNobody() = runTest(dispatcher) {
        val shared = ResolvedShareUrlUi.Track("deezer", "https://deezer.example/track/7", "Fen", "Tin Roof")
        val playlist = FfiPlaylist(
            id = "p", name = "Rain", comment = null, owner = "anna", songCount = 1L, durationSecs = 1L, coverArtId = null,
            isSmart = false, kind = "user", slug = null, changedAt = null, offlinePriority = false, updatedAt = 0L,
        )
        val late = listOf<Triple<String, String, (MainViewModel) -> Unit>>(
            Triple("a new playlist", "/api/playlists/create") { it.createPlaylist("Rain") },
            Triple("a new name", "/api/playlists/update") { it.updatePlaylist("p", "Rain", null) },
            Triple("a deleted playlist", "/api/playlists/delete") { it.deletePlaylist("p", "Rain") },
            Triple("songs for a playlist", "/api/playlists/add-tracks") {
                it.addToPlaylist(playlist, PlaylistAddition("Moth Lantern", "Hollow Pines", listOf("a")))
            },
            Triple("a song out of a playlist", "/api/playlists/remove-tracks") { it.removeTrackFromPlaylist("p", song) },
            Triple("a shared song", "/api/acquire-and-play") { it.addSharedTrackToLibrary(shared) },
            Triple("a song of the catalog", "/api/acquire-and-play") { it.getRemoteTrack(catalogSong("Tin Roof"), play = true) },
        )
        val vm = start()
        val told = late.mapNotNull { (what, path, press) ->
            val answer = hold(path)
            asked.clear()
            vm.dismissNotice()
            press(vm)
            waitFor(what) { path in asked }
            vm.disconnectSession()
            ends(vm)
            vm.dismissNotice()
            signIn(vm, "ben", core())
            vm.updateUiStateForTest { it.copy(playlistMutationInFlight = true) }
            answer.countDown()
            held.remove(path)
            Thread.sleep(50)
            settles()
            val shown = vm.uiState.value
            vm.updateUiStateForTest { it.copy(playlistMutationInFlight = false) }
            signIn(vm, "anna", core())
            shown.notice?.let { "$what: ${it.message}" } ?: "$what ended a change of ben".takeUnless { shown.playlistMutationInFlight }
        }
        assertEquals(emptyList<String>(), told)
        assertEquals(0, starts)
    }

    @Test
    fun aDecisionThatIsStillBeingWrittenDownIsNotLost() = runTest(dispatcher) {
        val written = CompletableDeferred<Unit>()
        val stub = core()
        val vm = start(
            object : CoreClient by stub {
                override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long {
                    written.await()
                    return stub.enqueueMutation(mutation)
                }
            },
        )
        vm.rateTrack("a", 4)
        settles()
        vm.disconnectSession()
        settles()
        written.complete(Unit)
        ends(vm)
        assertEquals(listOf(4), stub.enqueuedMutations.filterIsInstance<FfiOutboxMutation.Rate>().map { it.rating.toInt() })
    }

    @Test
    fun aLibraryThatIsClosedMeanwhileDoesNotStopTheApp() = runTest(dispatcher) {
        val vm = start(
            object : CoreClient by core() {
                override suspend fun getTrack(trackId: String): FfiTrack? = error("the pool is closed")
                override suspend fun clearTransferHistory(items: List<String>): UInt = error("the pool is closed")
                override suspend fun dismissTransfers(items: List<String>): UInt = error("the pool is closed")
            },
        )
        val here = catalogSong("Tin Roof")
        vm.updateUiStateForTest { it.copy(trackAcquireStates = mapOf(acquireTrackKey(here) to TrackAcquireState.InLibrary("gone"))) }
        vm.getRemoteTrack(here, play = true)
        vm.clearTransferHistory(listOf("one"))
        vm.dismissTransfers(listOf("one"))
        Thread.sleep(50)
        settles()
        assertTrue("it is asked for by its number", starts > 0)
    }

    private companion object {
        const val SERVER = "https://soulbeet.example.com"
        const val LOGOUT = "/api/auth/logout"
        const val LOGIN = "/api/auth/login"
        const val LET_IN = """{"auth_token":"t","auth_kind":"bearer","user_id":"u","username":"ben","role":"user"}"""
    }
}
