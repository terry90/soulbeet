package org.soulbeet.app

import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.NativeOidcController
import org.soulbeet.app.data.PendingOidcFlow
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import java.io.IOException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NativeOidcControllerTest {

    @Test
    fun aStorageOrKeystoreFailureStopsSignInBeforeOpeningTheBrowser() = runTest {
        for (error in listOf(SecurityException("Keystore unavailable"), IOException("Storage full"))) {
            val controller = NativeOidcController(
                apiClient = SoulbeetApiClient(),
                savePendingFlow = { throw error },
                readPendingFlow = { null },
                clearPendingFlow = {},
            )
            val result = controller.startSignIn("https://music.example.com") { error("Opened browser") }
            assertEquals(SignInFailure.BrowserStopped, SignInFailure.of(result.exceptionOrNull()!!))
            assertFalse(controller.state.value.isAwaitingBrowser)
        }
    }

    @Test
    fun aBrowserCallbackNeedsReadableStateAndASuccessfulClear() = runTest {
        for (canRead in listOf(false, true)) {
            var pending: PendingOidcFlow? = null
            val controller = NativeOidcController(
                apiClient = SoulbeetApiClient(),
                savePendingFlow = { pending = it },
                readPendingFlow = { if (canRead) pending else throw ClassCastException("Wrong field type") },
                clearPendingFlow = { throw IOException("Storage full") },
            )
            controller.startSignIn("https://music.example.com") { true }
            val result = controller.handleCallback("code", null, pending?.clientState, "phone")
            assertEquals(SignInFailure.BrowserStopped, SignInFailure.of(result.exceptionOrNull()!!))
            assertFalse(controller.state.value.isAwaitingBrowser)
            assertFalse(controller.state.value.isExchanging)
            controller.giveUp()
        }
    }

    @Test
    fun pkceS256MatchesRfc7636Vector() {
        // RFC 7636 Appendix B test vector
        val verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
        val expectedChallenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        assertEquals(expectedChallenge, NativeOidcController.computeS256Challenge(verifier))

        val generated = NativeOidcController.generateCodeVerifier()
        assertEquals(43, generated.length)
        assertFalse(generated.contains('='))
        assertFalse(generated.contains('+'))
        assertFalse(generated.contains('/'))
    }

    @Test
    fun startSignInPersistsFlowAndRejectsStateMismatch() = runTest {
        var stored: PendingOidcFlow? = null
        val controller = NativeOidcController(
            apiClient = SoulbeetApiClient(),
            savePendingFlow = { stored = it },
            readPendingFlow = { stored },
            clearPendingFlow = { stored = null },
            nowMs = { 1_000_000L },
        )

        var loginUrl = ""
        val started = controller.startSignIn("https://music.example.com/") { url ->
            loginUrl = url
            true
        }
        assertTrue(started.isSuccess)
        assertTrue(loginUrl.startsWith("https://music.example.com/api/auth/oidc/login?"))
        assertTrue(loginUrl.contains("native_redirect=soulbeet%3A%2F%2Fauth%2Fcallback"))
        assertTrue(loginUrl.contains("code_challenge="))
        assertTrue(loginUrl.contains("client_state="))
        assertNotNull(stored)
        assertTrue(controller.state.value.isAwaitingBrowser)

        val mismatch = controller.handleCallback(
            code = "handoff-code-1",
            error = null,
            returnedState = "wrong-state",
            deviceName = "Pixel 8",
        )
        assertTrue(mismatch.isFailure)
        assertNull("Pending flow must be cleared even on mismatch", stored)
        assertFalse(controller.state.value.isAwaitingBrowser)
        assertEquals(SignInFailure.BrowserStopped, SignInFailure.of(mismatch.exceptionOrNull()!!))
    }

    @Test
    fun withoutABrowserNothingIsWaitedForAndNothingIsKept() = runTest {
        var stored: PendingOidcFlow? = null
        val controller = NativeOidcController(
            apiClient = SoulbeetApiClient(),
            savePendingFlow = { stored = it },
            readPendingFlow = { stored },
            clearPendingFlow = { stored = null },
        )
        val started = controller.startSignIn("https://music.example.com") { false }
        assertEquals(SignInFailure.BrowserStopped, SignInFailure.of(started.exceptionOrNull()!!))
        assertFalse(controller.state.value.isAwaitingBrowser)
        assertNull(stored)
    }

    @Test
    fun handleCallbackExchangesCodeWithPersistedVerifier() = runTest {
        var stored: PendingOidcFlow? = null
        var capturedBody: JSONObject? = null
        val mockHttp = OkHttpClient.Builder()
            .addInterceptor(
                Interceptor { chain ->
                    val buf = Buffer()
                    chain.request().body?.writeTo(buf)
                    capturedBody = JSONObject(buf.readUtf8())
                    val body = """
                        {
                          "auth_token": "oidc-jwt-77",
                          "auth_kind": "bearer",
                          "user_id": "u-oidc",
                          "username": "carol",
                          "role": "user",
                          "password_change_required": false,
                          "bootstrap": {
                            "user_id": "u-oidc",
                            "username": "carol",
                            "is_admin": false,
                            "navidrome": {
                              "base_url": "/api/navidrome-proxy",
                              "username": "carol",
                              "subsonic_salt": "s3",
                              "subsonic_token": "t3",
                              "api_version": "1.16.1",
                              "client_name": "Soulbeet"
                            }
                          }
                        }
                    """.trimIndent()
                    Response.Builder()
                        .request(chain.request())
                        .protocol(Protocol.HTTP_1_1)
                        .code(200)
                        .message("OK")
                        .body(body.toResponseBody("application/json".toMediaType()))
                        .build()
                },
            )
            .build()

        val controller = NativeOidcController(
            apiClient = SoulbeetApiClient(mockHttp),
            savePendingFlow = { stored = it },
            readPendingFlow = { stored },
            clearPendingFlow = { stored = null },
            nowMs = { 5_000_000L },
        )

        controller.startSignIn("https://music.example.com") { true }
        val savedFlow = requireNotNull(stored)

        val res = controller.handleCallback(
            code = "handoff-ok-123",
            error = null,
            returnedState = savedFlow.clientState,
            deviceName = "Pixel 8",
        )
        assertTrue(res.isSuccess)
        assertEquals("handoff-ok-123", capturedBody?.getString("code"))
        assertEquals(savedFlow.codeVerifier, capturedBody?.getString("code_verifier"))
        assertEquals("android", capturedBody?.getString("platform"))
        assertEquals(StoredAuthKind.BEARER, res.getOrThrow().second.authKind)
        assertEquals("carol", res.getOrThrow().second.username)
        assertNull(stored)
    }

    @Test
    fun expiredFlowAndResumedWithoutCallbackHandledCleanly() = runTest {
        var now = 1_000_000L
        var stored: PendingOidcFlow? = null
        val controller = NativeOidcController(
            apiClient = SoulbeetApiClient(),
            savePendingFlow = { stored = it },
            readPendingFlow = { stored },
            clearPendingFlow = { stored = null },
            nowMs = { now },
        )

        controller.startSignIn("https://music.example.com") { true }
        assertTrue(controller.state.value.isAwaitingBrowser)
        controller.onResumedWithoutCallback()
        assertFalse(controller.state.value.isAwaitingBrowser)

        // Advance past 10-minute TTL
        now += NativeOidcController.FLOW_TTL_MS + 1_000L
        val res = controller.handleCallback(
            code = "late-code",
            error = null,
            returnedState = stored?.clientState,
            deviceName = "Pixel 8",
        )
        assertTrue(res.isFailure)
        assertEquals(SignInFailure.BrowserStopped, SignInFailure.of(res.exceptionOrNull()!!))
    }

    private fun answerTo(chain: Interceptor.Chain, status: Int, body: String) = Response.Builder()
        .request(chain.request())
        .protocol(Protocol.HTTP_1_1)
        .code(status)
        .message("x")
        .body(body.toResponseBody("application/json".toMediaType()))
        .build()

    private fun controllerFor(answer: (Interceptor.Chain) -> Response) = NativeOidcController(
        apiClient = SoulbeetApiClient(OkHttpClient.Builder().addInterceptor(Interceptor(answer)).build()),
        savePendingFlow = {},
        readPendingFlow = { null },
        clearPendingFlow = {},
    )

    @Test
    fun aRetryAsksOnceForTheOptionsAndNeverSignsIn() = runTest {
        val asked = CopyOnWriteArrayList<String>()
        val retryArrived = CountDownLatch(1)
        val letGo = CountDownLatch(1)
        val controller = controllerFor { chain ->
            asked += "${chain.request().method} ${chain.request().url.encodedPath}"
            if (asked.size == 1) {
                answerTo(chain, 503, "<html>")
            } else {
                retryArrived.countDown()
                letGo.await(10, TimeUnit.SECONDS)
                answerTo(chain, 200, """{"sso_provider":"Example ID","proxy_auth_enabled":false}""")
            }
        }
        controller.probeServerOptions("https://music.example.com")
        assertTrue(controller.state.value.optionsFailed)
        assertFalse(controller.state.value.isProbingOptions)
        // Typing the same address again is no retry.
        controller.probeServerOptions("https://music.example.com/")
        assertEquals(1, asked.size)

        val retry = launch { controller.probeServerOptions("https://music.example.com", retry = true) }
        runCurrent()
        retryArrived.await(10, TimeUnit.SECONDS)
        // The row keeps its button while it asks again, and a second press asks nothing.
        assertTrue(controller.state.value.isProbingOptions && controller.state.value.optionsFailed)
        controller.probeServerOptions("https://music.example.com", retry = true)
        letGo.countDown()
        retry.join()
        assertEquals(listOf("GET /api/auth/options", "GET /api/auth/options"), asked)
        assertFalse(controller.state.value.optionsFailed)
        assertEquals("Example ID", controller.state.value.ssoProviderName)
    }

    @Test
    fun anAnswerOfAnEarlierServerIsIgnored() = runTest {
        val arrived = CountDownLatch(1)
        val letGo = CountDownLatch(1)
        val controller = controllerFor { chain ->
            if (chain.request().url.host == "old.example.com") {
                arrived.countDown()
                letGo.await(10, TimeUnit.SECONDS)
                answerTo(chain, 200, """{"sso_provider":"Old ID"}""")
            } else {
                answerTo(chain, 503, "")
            }
        }
        val earlier = launch { controller.probeServerOptions("https://old.example.com") }
        runCurrent()
        arrived.await(10, TimeUnit.SECONDS)
        controller.probeServerOptions("https://new.example.com")
        letGo.countDown()
        earlier.join()
        with(controller.state.value) {
            assertEquals("https://new.example.com", probedServerUrl)
            assertNull(ssoProviderName)
            assertTrue(optionsFailed)
        }
    }
}
