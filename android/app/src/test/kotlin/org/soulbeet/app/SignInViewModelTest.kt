package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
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
import org.soulbeet.app.data.FailedSignIn
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.data.SignInPlace
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.core.FfiException
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.util.concurrent.CopyOnWriteArrayList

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
        SoulbeetCoreProvider.clear()
        Dispatchers.resetMain()
    }

    /** A server that lets everybody in, and a library that answers [bootstrap]. */
    private suspend fun model(bootstrap: FfiException): MainViewModel {
        val server = OkHttpClient.Builder().addInterceptor(
            Interceptor { chain ->
                asked += chain.request().url.encodedPath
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
        core.fetchBootstrapHandler = { throw bootstrap }
        val model = MainViewModel(ApplicationProvider.getApplicationContext<Application>(), SoulbeetApiClient(server))
        model.openCoreAction = { core }
        model.uiState.first { !it.isBooting }
        return model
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
}
