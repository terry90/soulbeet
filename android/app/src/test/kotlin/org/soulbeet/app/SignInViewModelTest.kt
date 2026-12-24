package org.soulbeet.app

import kotlinx.coroutines.test.runCurrent
import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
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
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiException
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

private const val SERVER = "https://music.example.com"
private const val LOGIN = "/api/auth/login"
private const val ME = "/api/auth/me"
private const val EXCHANGE = "/api/auth/handoff/exchange"
private const val REDEEM = "/api/auth/pairing/redeem"
private val PAIRING_LINK = "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=${"a".repeat(32)}"

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class SignInViewModelTest {
    private val dispatcher = StandardTestDispatcher()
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
        decryptSecret = { it },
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
                Response.Builder()
                    .request(chain.request())
                    .protocol(Protocol.HTTP_1_1)
                    .code(refused[chain.request().url.encodedPath] ?: 200)
                    .message("")
                    .header("Set-Cookie", "auth_token=session; Path=/")
                    .body(
                        """{"auth_token":"t","auth_kind":"bearer","user_id":"u","username":"$listener","role":"user"}"""
                            .toResponseBody("application/json".toMediaType()),
                    )
                    .build()
            },
        ).build()
        core.fetchBootstrapHandler = { if (bootstrap != null) throw bootstrap else library }
        val app = ApplicationProvider.getApplicationContext<Application>()
        val model = models.own(MainViewModel(app, SoulbeetApiClient(server), store))
        model.openCoreAction = { core }
        model.uiState.first { !it.isBooting }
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
}
