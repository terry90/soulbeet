package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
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
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

private const val SERVER = "https://music.example.com"

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class SignInViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val asked = CopyOnWriteArrayList<String>()
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
        SoulbeetCoreProvider.clear()
    }

    @After
    fun tearDown() {
        runBlocking {
            store.clearSession()
            store.clearPendingOidcFlow()
        }
        SoulbeetCoreProvider.clear()
        Dispatchers.resetMain()
    }

    // Robolectric has no AndroidKeyStore.
    private val store = AppPreferencesStore(
        ApplicationProvider.getApplicationContext<Application>(),
        encryptSecret = { it },
        decryptSecret = { it },
    )

    /** Paths whose answer stays back until its latch is released. */
    private val held = ConcurrentHashMap<String, CountDownLatch>()

    /** A server that lets everybody in, and a library that answers [bootstrap], or opens without one. */
    private suspend fun model(bootstrap: FfiException?): MainViewModel {
        val server = OkHttpClient.Builder().addInterceptor(
            Interceptor { chain ->
                asked += chain.request().url.encodedPath
                held[chain.request().url.encodedPath]?.await(10, TimeUnit.SECONDS)
                Response.Builder()
                    .request(chain.request())
                    .protocol(Protocol.HTTP_1_1)
                    .code(200)
                    .message("OK")
                    .header("Set-Cookie", "auth_token=session; Path=/")
                    .body(
                        """{"auth_token":"t","auth_kind":"bearer","user_id":"u","username":"mara","role":"user"}"""
                            .toResponseBody("application/json".toMediaType()),
                    )
                    .build()
            },
        ).build()
        core.fetchBootstrapHandler = { if (bootstrap != null) throw bootstrap else library }
        val app = ApplicationProvider.getApplicationContext<Application>()
        val model = MainViewModel(app, SoulbeetApiClient(server), store)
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
            assertEquals(listOf("/api/auth/login"), asked)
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
        assertEquals(listOf("/api/auth/pairing/redeem"), asked)
    }

    @Test
    fun aPairingLinkDuringAnotherSignInIsNotSentAndSaysSo() = runTest(dispatcher) {
        val link = "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=${"a".repeat(32)}"
        val model = model(FfiException.ServerHttp(503u, "the text of the server"))
        val answer = CountDownLatch(1).also { held["/api/auth/login"] = it }
        model.connectWithPassword(SERVER, "mara", "secret")
        val everyWay = listOf<(MainViewModel) -> Unit>(
            { it.handleIncomingRoute(IncomingRoute.DevicePairingUri(link)) },
            { it.onQrScanned(link) },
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
        assertEquals(listOf("/api/auth/login"), asked)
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
        assertEquals(listOf("/api/auth/login"), asked.filter { it.startsWith("/api/auth/") })
        assertNull(model.uiState.value.failedSignIn)
        assertEquals("mara", model.uiState.value.config.username)
    }

    @Test
    fun anAnswerForTheBrowserAfterAnotherSignInReplacesNobody() = runTest(dispatcher) {
        val model = model(bootstrap = null)
        val callback = model.openBrowser()
        val answer = CountDownLatch(1).also { held["/api/auth/handoff/exchange"] = it }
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
}
