package org.soulbeet.app

import kotlinx.coroutines.test.runCurrent
import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrl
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
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.FailedSignIn
import org.soulbeet.app.data.IncomingRoute
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.data.SignInPlace
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.MediaPlaybackUiState
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

private const val SERVER = "https://music.example.com"
private const val LOGIN = "/api/auth/login"
private const val REFRESH = "/api/auth/refresh"
private const val LYRICS = "/api/client/lyrics"
private const val ME = "/api/auth/me"
private const val EXCHANGE = "/api/auth/handoff/exchange"
private const val REDEEM = "/api/auth/pairing/redeem"
private val PAIRING_LINK = "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=${"a".repeat(32)}"

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class SignInViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val lyricAuth = CopyOnWriteArrayList<String?>()
    private fun session(days: Long): String {
        val exp = System.currentTimeMillis() / 1000 + days * 86_400L
        val claims = """{"sub":"u","jti":"device","exp":$exp,"iat":${exp - 30 * 86_400},"ver":1}"""
        return "e30." + java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(claims.toByteArray()) + ".test"
    }
    private val renewed = session(30)
    private var loginCookie = "session"
    private lateinit var api: SoulbeetApiClient
    private val asked = CopyOnWriteArrayList<String>()
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    @Before
    fun setUp() = SoulbeetCoreProvider.clear()

    @After
    fun tearDown() {
        // The view model may hold a lock of the store and needs its dispatcher to let go.
        runTest(dispatcher) {
            store.clearSession()
            store.clearPendingOidcFlow()
        }
        SoulbeetCoreProvider.clear()
    }

    // Robolectric has no AndroidKeyStore.
    private val store = AppPreferencesStore(
        ApplicationProvider.getApplicationContext<Application>(),
        encryptSecret = { it },
        decryptSecret = {
            if (it == "unreadable-verifier") throw SecurityException("Cannot read the saved sign-in")
            it
        },
    )

    /** Paths whose answer stays back until its latch is released. */
    private val held = ConcurrentHashMap<String, CountDownLatch>()

    private fun hold(path: String) = CountDownLatch(1).also { held[path] = it }

    /** Paths the server turns down, with the status it gives. */
    private val refused = ConcurrentHashMap<String, Int>()

    /** Who has the session or the key that the server sees. */
    @Volatile
    private var listener = "mara"

    /** What was asked of the server to sign in. */
    private fun signInsAsked() = asked.filter { it.startsWith("/api/auth/") }

    /** A server that lets everybody in unless [refused], and a library that answers [bootstrap], or opens without one. */
    private suspend fun model(bootstrap: FfiException?): MainViewModel {
        val server = OkHttpClient.Builder().addInterceptor(
            Interceptor { chain ->
                asked += chain.request().url.encodedPath
                held[chain.request().url.encodedPath]?.await(10, TimeUnit.SECONDS)
                val path = chain.request().url.encodedPath
                if (path == LYRICS) lyricAuth += chain.request().header("Authorization") ?: chain.request().header("Cookie")
                val cookie = if (path == REFRESH) renewed else loginCookie
                val body = when {
                    path != LYRICS -> """{"auth_token":"t","auth_kind":"bearer","user_id":"u","username":"$listener","role":"user"}"""
                    refused[path] != null -> "Invalid token: ExpiredSignature"
                    else -> """[{"synced":true,"lines":[{"start_ms":0,"text":"First line"}]}]"""
                }
                Response.Builder()
                    .request(chain.request())
                    .protocol(Protocol.HTTP_1_1)
                    .code(refused[chain.request().url.encodedPath] ?: 200)
                    .message("")
                    .header("Set-Cookie", "auth_token=$cookie; Path=/")
                    .body(body.toResponseBody("application/json".toMediaType()))
                    .build()
            },
        ).build()
        core.fetchBootstrapHandler = { if (bootstrap != null) throw bootstrap else library }
        val app = ApplicationProvider.getApplicationContext<Application>()
        api = SoulbeetApiClient(server)
        val model = models.own(MainViewModel(app, api, store))
        model.openCoreAction = { core }
        models.started(model)
        return model
    }

    private val library = FfiClientBootstrap(
        userId = "u",
        username = "mara",
        isAdmin = false,
        navidrome = null,
        promoteThreshold = 3u,
        autoDeleteEnabled = false,
        discoveryEnabled = false,
        scrobbleDiscoveryPreviews = null,
        scrobbleDiscoveryGeneration = null,
        locale = null,
    )

    /** Starts a sign-in in the browser and gives what the browser comes back with. */
    private suspend fun MainViewModel.openBrowser(): IncomingRoute.OidcCallback {
        var opened: String? = null
        startNativeSsoSignIn(SERVER) {
            opened = it
            true
        }
        oidcState.first { it.isAwaitingBrowser }
        val state = opened!!.toHttpUrl().queryParameter("client_state")
        return IncomingRoute.OidcCallback(code = "from-the-browser", error = null, state = state)
    }

    private suspend fun MainViewModel.failure(): FailedSignIn = uiState.first { it.failedSignIn != null }.failedSignIn!!

    private suspend fun pullBeforeExpiryCheck(registered: Boolean): MainViewModel {
        val model = model(bootstrap = null)
        val client = object : org.soulbeet.corebindings.CoreClient by core {
            override suspend fun drainOutbox(): org.soulbeet.core.FfiDrainReport {
                asked += "drain"
                return core.drainOutbox()
            }

            override suspend fun syncNow(forceFull: Boolean): org.soulbeet.core.FfiSyncReport {
                asked += if (forceFull) "full" else "sync"
                val access = store.getSnapshot().authToken
                if (access != renewed && access != "session") {
                    throw FfiException.ServerHttp(401u, "Invalid token: ExpiredSignature")
                }
                return org.soulbeet.core.FfiSyncReport(false, 0uL, 0uL, 0uL, 0uL, 0uL, 0uL, emptyList())
            }
        }
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(-1), "mara")
        val initial = store.getSnapshot()
        if (registered) assertTrue(store.renewSession(initial, initial.copy(renewalToken = "registered")))
        else refused[REFRESH] = 401
        model.uiState.first { it.config.isConfigured && (it.config.renewalToken != null) == registered }
        model.coreClientProvider = { client }
        return model
    }

    private suspend fun MainViewModel.pull() {
        triggerManualSync(forceFull = true)
        uiState.first { it.isSyncing }
        uiState.first { !it.isSyncing }
    }

    @Test
    fun pullRenewsBeforeQueuedEditsAndSyncWithoutOpeningLyrics() = runTest(dispatcher) {
        val model = pullBeforeExpiryCheck(true)
        model.pull()
        assertEquals(listOf(REFRESH, "drain", "full"), asked.filter { it in setOf(REFRESH, "drain", "full") })
        assertFalse(model.uiState.value.librarySyncFailed)
        assertFalse(model.uiState.value.needsSignIn)
        assertTrue(LYRICS !in asked)
    }

    @Test
    fun pullThatNeedsANewLoginKeepsPendingChangesAndResumesOnce() = runTest(dispatcher) {
        val model = pullBeforeExpiryCheck(false)
        model.pull()
        assertTrue(model.uiState.value.needsSignIn)
        assertFalse(model.uiState.value.librarySyncFailed)
        assertFalse("drain" in asked || "full" in asked)
        refused.remove(REFRESH)
        loginCookie = renewed
        model.signInAgain()
        model.connectWithPassword(SERVER, "mara", "password")
        val done = model.uiState.first {
            it.failedSignIn != null || it.librarySyncFailed || (!it.needsSignIn && !it.isSyncing && "full" in asked)
        }
        assertNull(done.failedSignIn)
        assertFalse(done.librarySyncFailed)
        assertEquals(1, asked.count { it == "drain" })
        assertEquals(1, asked.count { it == "full" })
        assertTrue(LYRICS !in asked)
    }

    @Test
    fun aManualRetryAfterAnOutageCanRenewImmediatelyWithoutLosingEdits() = runTest(dispatcher) {
        refused[REFRESH] = 503
        val answer = hold(REFRESH)
        val model = pullBeforeExpiryCheck(true)
        fun renewals() = asked.count { it == REFRESH }
        fun assertPullFailed() {
            assertTrue(model.uiState.value.librarySyncFailed)
            assertFalse(model.uiState.value.needsSignIn)
            assertFalse("drain" in asked || "full" in asked)
        }
        // Discover renews on its own once it can ask the server, at the latest when it tries again.
        withContext(Dispatchers.IO) { while (REFRESH !in asked) delay(5) }
        model.triggerManualSync(forceFull = true)
        model.uiState.first { it.isSyncing }
        answer.countDown()
        model.uiState.first { !it.isSyncing }
        assertEquals("a pull waits for the renewal on its way", 1, renewals())
        assertPullFailed()
        model.pull()
        assertEquals("a pull does not wait after a refusal", 2, renewals())
        assertPullFailed()
        refused.remove(REFRESH)
        model.pull()
        assertEquals(asked.toString(), 3, renewals())
        assertEquals(1, asked.count { it == "drain" })
        assertEquals(1, asked.count { it == "full" })
        assertFalse(model.uiState.value.librarySyncFailed)
    }

    @Test
    fun discoverPullWaitsForRenewalBeforeLoadingThePage() = runTest(dispatcher) {
        val model = pullBeforeExpiryCheck(false)
        model.refreshDiscoverNow()
        model.uiState.first { !it.isRefreshingDiscovery }
        assertTrue(model.uiState.value.needsSignIn)
        assertEquals(listOf(REFRESH), asked.toList())
    }

    @Test
    fun nearExpiryThePlayerRenewsBeforeAskingForLyrics() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        model.coreClientProvider = { core }
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(2), "mara")
        model.uiState.first { it.config.isConfigured }
        model.updateUiStateForTest { it.copy(playback = MediaPlaybackUiState(currentTrackId = "song")) }
        model.setShowLyricsPanel(true)
        val state = model.uiState.first { it.lyricsFetched && !it.isFetchingLyrics }
        assertEquals(1, asked.count { it == REFRESH })
        assertEquals(listOf("Bearer $renewed"), lyricAuth)
        assertEquals(renewed, store.getSnapshot().authToken)
        assertEquals("First line", state.lyricsData?.lines?.single()?.text)
    }

    private suspend fun expiredLyrics(): MainViewModel {
        val model = model(bootstrap = null)
        model.coreClientProvider = { core }
        store.saveSession(SERVER, StoredAuthKind.BEARER, "old-session", "mara")
        model.uiState.first { it.config.isConfigured }
        model.updateUiStateForTest {
            it.copy(playback = MediaPlaybackUiState(currentTrackId = "song"), showNowPlayingSheet = true)
        }
        refused[LYRICS] = 401
        model.setShowLyricsPanel(true)
        model.uiState.first { it.lyricsFetched && !it.isFetchingLyrics }
        return model
    }

    @Test
    fun expiredLyricsDoNotShowTheServerTokenErrorOrRetryTheSameSession() = runTest(dispatcher) {
        val model = expiredLyrics()
        assertNull(model.uiState.value.lyricsError)
        model.setShowLyricsPanel(false)
        model.setShowLyricsPanel(true)
        advanceUntilIdle()
        assertEquals(1, asked.count { it == LYRICS })
    }

    @Test
    fun recoveryCanBeCancelledAndTheNextSignInResumesTheSongInPlace() = runTest(dispatcher) {
        val model = expiredLyrics()
        assertTrue(model.uiState.value.needsSignIn)
        model.onLyricsAction()
        assertTrue(model.uiState.value.signingBackIn)
        model.cancelSignInAgain()
        assertFalse(model.uiState.value.signingBackIn)
        assertEquals("old-session", store.getSnapshot().authToken)
        assertEquals("song", model.uiState.value.playback.currentTrackId)

        model.openCoreAction = { error("The library must stay open") }
        refused.remove(LYRICS)
        model.onLyricsAction()
        model.connectWithPassword(SERVER, "mara", "password")
        val recovered = model.uiState.first { it.lyricsData != null || it.failedSignIn != null }
        assertNull(recovered.failedSignIn)
        assertFalse(recovered.signingBackIn || recovered.needsSignIn)
        assertEquals("First line", recovered.lyricsData?.lines?.single()?.text)
        assertEquals(listOf("Bearer old-session", "auth_token=session"), lyricAuth)
        assertEquals("session", store.getSnapshot().authToken)
    }

    @Test
    fun recoveryRefusesAnotherListenersKeyAndNeverSendsACodeToAnotherServer() = runTest(dispatcher) {
        val model = expiredLyrics()
        model.onLyricsAction()
        model.openQrScanner()
        model.onQrScanned(PAIRING_LINK.replace("music.example", "other.example"))
        assertEquals(SignInFailure.CodeRefused, model.pairingState.first { it.failure != null }.failure)
        model.dismissQrScanner()
        listener = "another"
        model.connectWithToken(SERVER, "a-key", true)
        assertEquals(SignInFailure.Key, model.failure().failure)
        assertEquals(listOf(ME), signInsAsked())
        assertEquals("old-session", store.getSnapshot().authToken)
        assertTrue(model.uiState.value.signingBackIn)
    }

    @Test
    fun aBrowserRecoveryReturnsAfterRecreationOnlyWithItsPendingState() = runTest(dispatcher) {
        val model = expiredLyrics()
        model.onLyricsAction()
        val callback = model.openBrowser()
        refused.remove(LYRICS)
        model.updateUiStateForTest { it.copy(signingBackIn = false, needsSignIn = false) }
        model.handleIncomingRoute(callback)
        repeat(150) {
            if (!asked.contains(EXCHANGE)) {
                runCurrent()
                Thread.sleep(5)
            }
        }
        assertEquals(1, asked.count { it == EXCHANGE })
        model.uiState.first { it.connecting == null && !it.signingBackIn }
        assertEquals("t", store.getSnapshot().authToken)
    }

    @Test
    fun anOutageWhileRenewingDoesNotDiscardAUsableSessionOrLoop() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        model.coreClientProvider = { core }
        val access = session(1)
        // Discover renews on its own as soon as the account is there.
        refused[REFRESH] = 503
        store.saveSession(SERVER, StoredAuthKind.COOKIE, access, "mara")
        model.uiState.first { it.config.isConfigured }
        model.updateUiStateForTest { it.copy(playback = MediaPlaybackUiState(currentTrackId = "song")) }
        repeat(2) {
            model.fetchCurrentTrackLyrics()
            val state = model.uiState.first { it.lyricsFetched && !it.isFetchingLyrics }
            assertFalse(state.needsSignIn)
            assertEquals("First line", state.lyricsData?.lines?.single()?.text)
        }
        assertEquals(1, asked.count { it == REFRESH })
        assertEquals(access, store.getSnapshot().authToken)
    }

    @Test
    fun wakeAndSyncAndLyricsShareOneRenewalAfterALongAbsence() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(-15), "mara")
        val initial = store.getSnapshot()
        val expired = initial.copy(renewalToken = "registered")
        assertTrue(store.renewSession(initial, expired))
        var leaving = false
        val sessions = SessionRenewal(store, api, { core }, { leaving })
        val results = List(3) { async { sessions.current(expired) } }.awaitAll()
        assertTrue(results.all { it?.authToken == renewed && it.renewalToken == "registered" })
        assertEquals(renewed, sessions.current(expired, rejected = true)?.authToken)
        assertEquals(renewed, sessions.current(store.getSnapshot())?.authToken)
        leaving = true
        assertNull(sessions.current(expired))
        assertEquals(listOf(REFRESH), signInsAsked())
    }

    @Test
    fun aRefusedRenewalDoesNotTurnEverySongIntoAnotherLoginAttempt() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        // Discover renews on its own as soon as the account is there.
        refused[REFRESH] = 401
        refused[LYRICS] = 401
        store.saveSession(SERVER, StoredAuthKind.COOKIE, session(-1), "mara")
        val initial = store.getSnapshot()
        assertTrue(store.renewSession(initial, initial.copy(renewalToken = "revoked")))
        model.uiState.first { it.config.renewalToken != null }
        model.coreClientProvider = { core }
        model.updateUiStateForTest { it.copy(playback = MediaPlaybackUiState(currentTrackId = "song")) }
        model.setShowLyricsPanel(true)
        assertTrue(model.uiState.first { it.lyricsFetched && !it.isFetchingLyrics }.needsSignIn)
        model.fetchCurrentTrackLyrics()
        advanceUntilIdle()
        assertEquals(listOf(REFRESH), signInsAsked())
        assertTrue(lyricAuth.isEmpty())
    }

    @Test
    fun aNewLoginCannotInheritAnInFlightRenewal() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(1), "mara")
        val initial = store.getSnapshot()
        val response = hold(REFRESH)
        val sessions = SessionRenewal(store, api, { core }, { false })
        val reply = async { sessions.current(initial) }
        repeat(150) {
            if (REFRESH !in asked) {
                runCurrent()
                Thread.sleep(5)
            }
        }
        try {
            assertTrue(REFRESH in asked)
            store.saveSession(SERVER, StoredAuthKind.BEARER, "new-session", "alex")
        } finally {
            response.countDown()
        }
        assertNull(reply.await())
        assertEquals("new-session", store.getSnapshot().authToken)
        assertEquals("alex", store.getSnapshot().username)
    }

    @Test
    fun twoPressesSendOneSignInAndALibraryThatRefusesBlamesNoPassword() = runTest(dispatcher) {
        for (status in listOf<UShort>(401u, 403u, 503u)) {
            asked.clear()
            val model = model(FfiException.ServerHttp(status, "the text of the server"))
            model.connectWithPassword(SERVER, "mara", "secret")
            assertEquals(SignInPlace.PASSWORD, model.uiState.value.connecting)
            model.connectWithPassword(SERVER, "mara", "secret")
            model.connectWithToken(SERVER, "a-key", isBearer = true)
            assertEquals(FailedSignIn(SignInPlace.PASSWORD, SignInFailure.Unavailable, 1), model.failure())
            assertNull(model.uiState.value.connecting)
            assertFalse(model.uiState.value.config.isConfigured)
            assertEquals(listOf(LOGIN), asked)
        }
    }

    @Test
    fun aRefusedKeyIsToldAtTheKeyAndAnOutageDoesNotBlameIt() = runTest(dispatcher) {
        for ((status, failure) in listOf<Pair<UShort, SignInFailure>>(
            401u.toUShort() to SignInFailure.Key,
            403u.toUShort() to SignInFailure.Key,
            503u.toUShort() to SignInFailure.Unavailable,
        )) {
            val model = model(FfiException.ServerHttp(status, "the text of the server"))
            model.connectWithToken(SERVER, "a-key", isBearer = true)
            assertEquals(FailedSignIn(SignInPlace.KEY, failure, 1), model.failure())
            model.forgetSignInFailure()
            assertNull(model.uiState.value.failedSignIn)
        }
        assertTrue(asked.isEmpty())
    }

    @Test
    fun aCodeWhoseLibraryDoesNotOpenIsToldOnTheSheet() = runTest(dispatcher) {
        val model = model(FfiException.ServerHttp(401u, "the text of the server"))
        model.openQrScanner()
        model.redeemManualPairingCode(SERVER, "K7P4-M9X2")
        val told = model.pairingState.first { it.failure != null }
        assertEquals(SignInFailure.Unavailable, told.failure)
        assertTrue(told.isSheetOpen)
        assertFalse(told.isRedeeming)
        assertNull(model.uiState.first { it.connecting == null }.failedSignIn)
        assertEquals(listOf(REDEEM), asked)
    }

    @Test
    fun aPairingLinkDuringAnotherSignInIsNotSentAndSaysSo() = runTest(dispatcher) {
        val model = model(FfiException.ServerHttp(503u, "the text of the server"))
        val answer = hold(LOGIN)
        model.connectWithPassword(SERVER, "mara", "secret")
        val everyWay = listOf<(MainViewModel) -> Unit>(
            { it.handleIncomingRoute(IncomingRoute.DevicePairingUri(PAIRING_LINK)) },
            { it.onQrScanned(PAIRING_LINK) },
            { it.redeemManualPairingCode(SERVER, "K7P4-M9X2") },
        )
        for (send in everyWay) {
            model.openQrScanner()
            send(model)
            val told = model.pairingState.first { it.failure != null || it.isRedeeming }
            assertEquals(SignInFailure.Unavailable, told.failure)
            assertTrue(told.isSheetOpen)
            assertFalse(told.isRedeeming)
            assertFalse("The code can be sent again", told.codeSpent)
        }
        answer.countDown()
        assertEquals(SignInPlace.PASSWORD, model.failure().place)
        assertEquals(listOf(LOGIN), asked)
    }

    @Test
    fun aSecondPairingLinkIsSentWhenTheFirstOneFails() = runTest(dispatcher) {
        val model = model(FfiException.ServerHttp(503u, "the text of the server"))
        refused[REDEEM] = 401
        val answer = hold(REDEEM)
        model.handleIncomingRoute(IncomingRoute.DevicePairingUri(PAIRING_LINK))
        model.pairingState.first { it.isRedeeming }
        model.handleIncomingRoute(IncomingRoute.DevicePairingUri(PAIRING_LINK.replace("a".repeat(32), "b".repeat(32))))
        runCurrent()
        answer.countDown()
        repeat(300) {
            if (asked.size < 2) {
                Thread.sleep(10)
                advanceUntilIdle()
            }
        }
        assertEquals(listOf(REDEEM, REDEEM), asked)
    }

    @Test
    fun aCallbackWithAnUnreadableVerifierLeavesTheSignedInAccountAlone() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        model.connectWithPassword(SERVER, "mara", "secret")
        model.uiState.first { it.config.isConfigured && it.connecting == null }
        store.savePendingOidcFlow(SERVER, "unreadable-verifier", "state", System.currentTimeMillis())
        model.handleIncomingRoute(IncomingRoute.OidcCallback(code = "from-the-browser", error = null, state = "state"))
        advanceUntilIdle()
        assertEquals(listOf(LOGIN), signInsAsked())
        assertFalse(model.uiState.value.signingBackIn)
        assertEquals("mara", model.uiState.value.config.username)
    }

    @Test
    fun aBrowserSignInStillOpenEndsWithAnyOtherOne() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        val callback = model.openBrowser()
        model.connectWithPassword(SERVER, "mara", "secret")
        model.uiState.first { it.config.isConfigured && it.connecting == null }
        assertFalse(model.oidcState.value.isAwaitingBrowser)
        assertNull(store.readPendingOidcFlow())

        model.handleIncomingRoute(callback)
        advanceUntilIdle()
        assertEquals(listOf(LOGIN), signInsAsked())
        assertNull(model.uiState.value.failedSignIn)
        assertEquals("mara", model.uiState.value.config.username)
    }

    @Test
    fun anAnswerForTheBrowserAfterAnotherSignInReplacesNobody() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        val callback = model.openBrowser()
        val answer = hold(EXCHANGE)
        model.handleIncomingRoute(callback)
        model.oidcState.first { it.isExchanging }
        model.connectWithPassword(SERVER, "mara", "secret")
        val signedIn = model.uiState.first { it.config.isConfigured && it.connecting == null }.config
        model.uiState.first { !it.isCompletingInitialSync }
        answer.countDown()
        model.oidcState.first { !it.isExchanging }
        advanceUntilIdle()
        assertEquals(signedIn.authToken, model.uiState.value.config.authToken)
        assertEquals(StoredAuthKind.COOKIE, model.uiState.value.config.authKind)
        assertNull(model.uiState.value.connecting)
    }

    @Test
    fun noCodeIsSentWhileTheBrowserSignsIn() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        val callback = model.openBrowser()
        val answer = hold(EXCHANGE)
        model.handleIncomingRoute(callback)
        model.oidcState.first { it.isExchanging }
        model.handleIncomingRoute(IncomingRoute.DevicePairingUri(PAIRING_LINK))
        val told = model.pairingState.first { it.failure != null || it.isRedeeming }
        assertEquals(SignInFailure.Unavailable, told.failure)
        assertFalse("The code can be sent again", told.codeSpent)
        answer.countDown()
        model.uiState.first { it.config.isConfigured && it.connecting == null }
        assertEquals(listOf(EXCHANGE), signInsAsked())
    }

    @Test
    fun theBrowserIsNotAnsweredWhileACodeSignsIn() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        val callback = model.openBrowser()
        val answer = hold(REDEEM)
        model.openQrScanner()
        model.redeemManualPairingCode(SERVER, "K7P4-M9X2")
        model.pairingState.first { it.isRedeeming }
        model.handleIncomingRoute(callback)
        // What the callback reads first comes from a disk.
        repeat(5) {
            store.getSnapshot()
            advanceUntilIdle()
        }
        assertTrue(model.pairingState.value.isRedeeming)
        answer.countDown()
        model.uiState.first { it.config.isConfigured && it.connecting == null }
        assertEquals(listOf(REDEEM), signInsAsked())
        assertNull(model.uiState.value.failedSignIn)
    }

    @Test
    fun aSecondLinkWhileACodeSignsInIsNotSent() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        val answer = hold(REDEEM)
        model.handleIncomingRoute(IncomingRoute.DevicePairingUri(PAIRING_LINK))
        model.pairingState.first { it.isRedeeming }
        model.handleIncomingRoute(IncomingRoute.DevicePairingUri(PAIRING_LINK.dropLast(1) + "b"))
        repeat(5) {
            store.getSnapshot()
            advanceUntilIdle()
        }
        assertTrue(model.pairingState.value.isRedeeming)
        assertNull("nobody is signed in yet", model.uiState.value.notice)
        answer.countDown()
        model.uiState.first { it.config.isConfigured && it.connecting == null }
        assertEquals(listOf(REDEEM), signInsAsked())
    }

    @Test
    fun whatWaitsOfAnotherAccountIsGoneBeforeTheNextOneOpensTheLibrary() = runTest(dispatcher) {
        val dir = File(ApplicationProvider.getApplicationContext<Application>().filesDir, "soulbeet_core")
        val files = listOf("client_core.db", "client_core.db-wal", "client_core.db-shm").map { File(dir, it) }
        fun leave() = files.onEach { it.parentFile!!.mkdirs() }.forEach { it.writeText("one star") }
        val model = model(bootstrap = null)
        var found: List<File>? = null
        model.openCoreAction = {
            found = files.filter(File::exists)
            core
        }
        leave()
        model.connectWithPassword(SERVER, "mara", "secret")
        model.uiState.first { it.config.isConfigured && it.connecting == null }
        assertEquals(emptyList<File>(), found)

        // Signing out could not delete it, and it still cannot be deleted.
        store.clearSession()
        found = null
        File(files.first(), "in use").mkdirs()
        val next = model(bootstrap = null)
        next.openCoreAction = {
            found = emptyList()
            core
        }
        next.connectWithPassword(SERVER, "mara", "secret")
        assertEquals(FailedSignIn(SignInPlace.PASSWORD, SignInFailure.Unavailable, 1), next.failure())
        assertNull("nobody opens it", found)
        assertFalse(next.uiState.value.config.isConfigured)
        files.first().deleteRecursively()

        // The same listener comes back after the key on the phone was lost.
        store.saveSession(SERVER, StoredAuthKind.COOKIE, "", "mara", null, "user")
        leave()
        next.connectWithPassword(SERVER, "mara", "secret")
        next.uiState.first { it.config.isConfigured && it.connecting == null }
        assertEquals(files, files.filter(File::exists))
        files.forEach(File::delete)
    }

    @Test
    fun aKeyOpensTheLibraryAgainOnlyForTheListenerItBelongsTo() = runTest(dispatcher) {
        val dir = File(ApplicationProvider.getApplicationContext<Application>().filesDir, "soulbeet_core")
        val waiting = File(dir, "client_core.db")
        for ((name, stays) in listOf("mara" to true, "ada" to false)) {
            // The key on the phone was lost, the name was not.
            store.saveSession(SERVER, StoredAuthKind.BEARER, "", "mara", null, "user")
            dir.mkdirs()
            waiting.writeText("one star")
            val model = model(bootstrap = null)
            var found: Boolean? = null
            model.openCoreAction = {
                found = waiting.exists()
                core
            }
            refused[ME] = 401
            model.connectWithToken(SERVER, "wrong", isBearer = true)
            assertEquals(FailedSignIn(SignInPlace.KEY, SignInFailure.Key, 1), model.failure())
            assertNull("nobody opens it", found)
            assertTrue("a wrong key costs nothing", waiting.exists())

            refused.clear()
            listener = name
            model.connectWithToken(SERVER, "a-key", isBearer = true)
            model.uiState.first { it.config.isConfigured && it.connecting == null }
            assertEquals(name, stays, found)
            store.clearSession()
            waiting.delete()
        }
    }

    @Test
    fun aFailedBrowserSignInLeavesTheOneThatRunsAlone() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        val callback = model.openBrowser()
        val (browser, password) = hold(EXCHANGE) to hold(LOGIN)
        refused[EXCHANGE] = 503
        model.handleIncomingRoute(callback)
        model.oidcState.first { it.isExchanging }
        model.connectWithPassword(SERVER, "mara", "secret")
        browser.countDown()
        model.oidcState.first { !it.isExchanging }
        advanceUntilIdle()
        assertEquals(SignInPlace.PASSWORD, model.uiState.value.connecting)
        assertNull(model.uiState.value.failedSignIn)
        password.countDown()
        model.uiState.first { it.config.isConfigured && it.connecting == null }
        assertNull(model.uiState.value.failedSignIn)
    }

    @Test
    fun aCodeThatWentThroughBesideAnotherSignInIsUsedUp() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        val (code, password) = hold(REDEEM) to hold(LOGIN)
        model.openQrScanner()
        model.redeemManualPairingCode(SERVER, "K7P4-M9X2")
        model.pairingState.first { it.isRedeeming }
        model.connectWithPassword(SERVER, "mara", "secret")
        code.countDown()
        val told = model.pairingState.first { it.failure != null }
        assertEquals(SignInFailure.Unavailable, told.failure)
        assertFalse(told.isRedeeming)
        assertTrue("The code cannot be sent again", told.codeSpent)
        assertEquals(SignInPlace.PASSWORD, model.uiState.value.connecting)
        password.countDown()
        model.uiState.first { it.config.isConfigured && it.connecting == null }
        assertEquals(StoredAuthKind.COOKIE, model.uiState.value.config.authKind)
    }

    private fun sessionClient(delegate: CoreClient): SessionCoreClient {
        lateinit var wrapped: SessionCoreClient
        val sessions = SessionRenewal(store, api, { wrapped }, { false })
        wrapped = SessionCoreClient(delegate, sessions)
        return wrapped
    }

    @Test
    fun aRefusedEnrollmentDoesNotBlockAStillValidPastedKey() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(20), "mara")
        val saved = store.getSnapshot()
        refused[REFRESH] = 401
        val sessions = SessionRenewal(store, api, { core }, { false })
        assertEquals(saved.authToken, sessions.current(saved)?.authToken)
        assertFalse(sessions.needsSignIn(saved))
    }

    @Test
    fun changingPasswordRenewsAnExpiredSessionBeforeTheWrite() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(-1), "mara")
        val saved = store.getSnapshot()
        assertTrue(store.renewSession(saved, saved.copy(renewalToken = "grant")))
        val client = object : CoreClient by core {
            override suspend fun changePassword(currentPassword: String, newPassword: String): String {
                assertEquals(renewed, store.getSnapshot().authToken)
                return "new"
            }
        }
        val sessions = SessionRenewal(store, api, { client }, { false })
        assertEquals("new", sessions.changePassword(client, "old", "new")?.authToken)
        assertEquals(listOf(REFRESH), signInsAsked())
    }

    @Test
    fun onlyARejectedProxySessionCanRotatePlaybackHeaders() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(20), "mara")
        val initial = store.getSnapshot()
        assertTrue(store.renewSession(initial, initial.copy(renewalToken = "registered")))
        val proxy = "$SERVER/api/navidrome-proxy/rest/stream?u=mara"
        val client = object : CoreClient by core {
            override suspend fun playbackSessionHeaders(url: String): List<FfiHttpHeader> {
                if (url != proxy) return emptyList()
                return listOf(FfiHttpHeader("Authorization", "Bearer ${store.getSnapshot().authToken}"))
            }
        }
        val sessions = SessionRenewal(store, api, { client }, { false })
        val original = client.playbackSessionHeaders(proxy)
        assertFalse(sessions.recoverPlaybackSession(client, "https://music.example.net/stream", original))
        assertTrue(signInsAsked().isEmpty())
        assertFalse(sessions.recoverPlaybackSession(client, proxy, original))
        refused[ME] = 401
        assertTrue(sessions.recoverPlaybackSession(client, proxy, original))
        assertFalse(sessions.recoverPlaybackSession(client, proxy, original))
        assertEquals(listOf(ME, ME, REFRESH), signInsAsked())
    }

    @Test
    fun nativeSessionReadRetriesOnceWithTheReplacementCredential() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(20), "mara")
        val initial = store.getSnapshot()
        assertTrue(store.renewSession(initial, initial.copy(renewalToken = "registered")))
        var reads = 0
        val client = sessionClient(object : CoreClient by core {
            override suspend fun getUnreadNotificationCount(): ULong {
                if (++reads == 1) throw FfiException.ServerHttp(401u, "Invalid token: ExpiredSignature")
                assertEquals(renewed, store.getSnapshot().authToken)
                return 3uL
            }
        })
        assertEquals(3uL, client.getUnreadNotificationCount())
        assertEquals(2, reads)
        assertEquals(listOf(REFRESH), signInsAsked())
    }

    @Test
    fun nativeSessionRefreshesBeforeWritingAndNeverReplaysTheWrite() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.COOKIE, session(1), "mara")
        val writes = mutableListOf<String>()
        val client = sessionClient(object : CoreClient by core {
            override suspend fun markNotificationsRead(ids: List<String>, all: Boolean): ULong {
                writes += store.getSnapshot().authToken
                throw FfiException.ServerHttp(401u, "Invalid token: ExpiredSignature")
            }
        })
        assertNull(client.getTrack("missing"))
        assertTrue(signInsAsked().isEmpty())
        val result = runCatching { client.markNotificationsRead(listOf("id"), false) }
        assertTrue(result.isFailure)
        assertEquals(listOf(renewed), writes)
        assertEquals(listOf(REFRESH), signInsAsked())
    }

    @Test
    fun nativeSessionDoesNotRetrySyncOrTreatAMusicServerRefusalAsSignOut() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.COOKIE, session(20), "mara")
        val initial = store.getSnapshot()
        assertTrue(store.renewSession(initial, initial.copy(renewalToken = "registered")))
        var syncs = 0
        val client = sessionClient(object : CoreClient by core {
            override suspend fun syncNow(forceFull: Boolean): Nothing {
                ++syncs
                throw FfiException.ServerHttp(401u, "Music server refused credentials")
            }
        })
        assertTrue(runCatching { client.syncNow(false) }.isFailure)
        assertEquals(1, syncs)
        assertEquals(listOf(ME), signInsAsked())
        assertEquals(initial.authToken, store.getSnapshot().authToken)
    }

    @Test
    fun nativeSessionPreparesAnOutboxDrainOnceAndLeavesRetriesToRust() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(-1), "mara")
        val initial = store.getSnapshot()
        assertTrue(store.renewSession(initial, initial.copy(renewalToken = "registered")))
        val drains = mutableListOf<String>()
        val client = sessionClient(object : CoreClient by core {
            override suspend fun drainOutbox(): Nothing {
                drains += store.getSnapshot().authToken
                throw FfiException.ServerHttp(401u, "Expired")
            }
        })
        assertTrue(runCatching { client.drainOutbox() }.isFailure)
        assertEquals(listOf(renewed), drains)
        assertEquals(listOf(REFRESH), signInsAsked())
    }

    @Test
    fun nativeSessionOnlyChecksPlaybackWhenRustProvidesAProxyHeader() = runTest(dispatcher) {
        model(bootstrap = null)
        store.saveSession(SERVER, StoredAuthKind.BEARER, session(1), "mara")
        val profile = FfiAudioQualityProfile.LosslessFlac
        val local = FfiPlaybackSource.LocalFile("saved", "flac", null)
        val external = FfiPlaybackSource.StreamUrl("https://music.example.net/stream", "flac", null, emptyList())
        val proxy = "$SERVER/api/navidrome-proxy/rest/stream?u=mara"
        val client = sessionClient(object : CoreClient by core {
            override suspend fun resolvePlaybackSourceWithOffline(
                trackId: String,
                profile: FfiAudioQualityProfile,
                offlineOnly: Boolean,
            ) = when (trackId) {
                "saved" -> local
                "direct" -> external
                else -> FfiPlaybackSource.StreamUrl(proxy, "flac", null, playbackSessionHeaders(proxy))
            }

            override suspend fun playbackSessionHeaders(url: String): List<FfiHttpHeader> {
                if (url != proxy) return emptyList()
                return listOf(FfiHttpHeader("Authorization", "Bearer ${store.getSnapshot().authToken}"))
            }
        })
        assertEquals(local, client.resolvePlaybackSourceWithOffline("saved", profile, true))
        assertEquals(external, client.resolvePlaybackSourceWithOffline("direct", profile, false))
        assertTrue(client.playbackSessionHeaders(external.url).isEmpty())
        assertTrue(signInsAsked().isEmpty())
        val stream = client.resolvePlaybackSourceWithOffline("proxy", profile, false) as FfiPlaybackSource.StreamUrl
        assertEquals("Bearer $renewed", stream.headers.single().value)
        assertEquals(stream.headers, client.playbackSessionHeaders(proxy))
        assertEquals(listOf(REFRESH), signInsAsked())
    }
}
