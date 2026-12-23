package org.soulbeet.app

import kotlinx.coroutines.async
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
import org.soulbeet.app.data.DevicePairingController
import org.soulbeet.app.data.DevicePairingUiState
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class DevicePairingControllerTest {

    @Test
    fun parsePairingUriRoundTripsAndRejectsMalformedInputs() {
        val tok = "abcdefghijklmnopqrstuvwxyz0123456789_-ABCDE"
        val uri = "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com%2F&t=$tok"
        val parsed = DevicePairingController.parsePairingUri(uri)
        assertNotNull(parsed)
        assertEquals("https://music.example.com", parsed!!.serverUrl)
        assertEquals(tok, parsed.token)

        val badInputs = listOf(
            "https://music.example.com",
            "soulbeet://pair?v=2&s=https%3A%2F%2Fmusic.example.com&t=$tok",
            "soulbeet://pair?v=1&s=javascript%3Aalert(1)&t=$tok",
            "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=short",
            "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com",
        )
        for (bad in badInputs) {
            assertNull("Expected null for $bad", DevicePairingController.parsePairingUri(bad))
        }
    }

    @Test
    fun manualCodeNormalizationHandlesHyphensSpacesAndCrockfordLookalikes() {
        assertEquals("K7P4M9X2", DevicePairingController.normalizeManualCode("k7p4-m9x2"))
        assertEquals("K7P4M9X2", DevicePairingController.normalizeManualCode("  k7p4  m9x2 "))
        assertEquals("01101234", DevicePairingController.normalizeManualCode("oIl0-1234"))
        assertEquals("K7P4-M9X2", DevicePairingController.formatManualCode("K7P4M9X2"))

        for (bad in listOf("", "K7P4-M9X", "K7P4-M9X22", "K7P4-U9X2", "K7P4!M9X")) {
            assertNull("Expected null for $bad", DevicePairingController.normalizeManualCode(bad))
        }
    }

    @Test
    fun publicHttpQrTriggersCleartextConfirmationBeforeRedeem() = runTest {
        var networkCalls = 0
        val client = OkHttpClient.Builder()
            .addInterceptor(
                Interceptor { chain ->
                    networkCalls++
                    val body = """
                        {
                          "auth_token": "jwt-token-123",
                          "auth_kind": "bearer",
                          "user_id": "u-1",
                          "username": "alice",
                          "role": "user",
                          "password_change_required": false,
                          "bootstrap": {
                            "user_id": "u-1",
                            "username": "alice",
                            "is_admin": false,
                            "navidrome": {
                              "base_url": "/api/navidrome-proxy",
                              "username": "alice",
                              "subsonic_salt": "salt1",
                              "subsonic_token": "tok1",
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

        val controller = DevicePairingController(SoulbeetApiClient(client))
        val tok = "abcdefghijklmnopqrstuvwxyz0123456789_-ABCDE"
        val publicHttpQr = "soulbeet://pair?v=1&s=http%3A%2F%2Fmusic.example.com&t=$tok"

        val gated = controller.handleScannedQrPayload(publicHttpQr, "Pixel 8")
        assertNull("Public HTTP QR must pause for confirmation", gated)
        assertEquals(0, networkCalls)
        assertNotNull(controller.state.value.pendingCleartextConfirm)

        val confirmed = controller.confirmCleartextRedemption("Pixel 8")
        assertNotNull(confirmed)
        assertTrue(confirmed!!.isSuccess)
        assertEquals(1, networkCalls)
        val (serverUrl, exchange) = confirmed.getOrThrow()
        assertEquals("http://music.example.com", serverUrl)
        assertEquals("jwt-token-123", exchange.authToken)
        assertEquals(StoredAuthKind.BEARER, exchange.authKind)
        assertEquals("http://music.example.com/api/navidrome-proxy", exchange.navidrome?.baseUrl)
    }

    @Test
    fun redeemManualCodeSendsFormattedCodeAndResolvesBootstrap() = runTest {
        var capturedBody: JSONObject? = null
        val client = OkHttpClient.Builder()
            .addInterceptor(
                Interceptor { chain ->
                    val buf = Buffer()
                    chain.request().body?.writeTo(buf)
                    capturedBody = JSONObject(buf.readUtf8())
                    val body = """
                        {
                          "auth_token": "jwt-manual-99",
                          "auth_kind": "bearer",
                          "user_id": "u-2",
                          "username": "bob",
                          "role": "user",
                          "password_change_required": false,
                          "bootstrap": {
                            "user_id": "u-2",
                            "username": "bob",
                            "is_admin": false,
                            "navidrome": {
                              "base_url": "/api/navidrome-proxy",
                              "username": "bob",
                              "subsonic_salt": "salt2",
                              "subsonic_token": "tok2",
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

        val controller = DevicePairingController(SoulbeetApiClient(client))
        val res = controller.redeemManualCode("https://music.example.com/", "k7p4 m9x2", "Pixel 9")
        assertTrue(res.isSuccess)
        assertTrue("Works until the session is set up", controller.state.value.isRedeeming)
        assertTrue(controller.state.value.codeSpent)
        assertEquals("K7P4-M9X2", capturedBody?.getString("manual_code"))
        assertEquals("android", capturedBody?.getString("platform"))
        assertEquals("Pixel 9", capturedBody?.getString("device_name"))
        assertEquals("https://music.example.com/api/navidrome-proxy", res.getOrThrow().second.navidrome?.baseUrl)
    }
    @Test
    fun aFailedPairingSaysWhyAndStaysOnTheSheet() = runTest {
        var status = 409
        val client = OkHttpClient.Builder().addInterceptor(
            Interceptor { chain ->
                Response.Builder()
                    .request(chain.request())
                    .protocol(Protocol.HTTP_1_1)
                    .code(status)
                    .message("x")
                    .body("".toResponseBody("application/json".toMediaType()))
                    .build()
            },
        ).build()
        val controller = DevicePairingController(SoulbeetApiClient(client))
        controller.openSheet()
        suspend fun pair(server: String, code: String): SignInFailure? {
            controller.redeemManualCode(server, code, "Pixel 9")
            assertTrue(controller.state.value.isSheetOpen)
            assertFalse(controller.state.value.isRedeeming)
            return controller.state.value.failure
        }
        val server = "https://music.example.com"
        assertEquals(SignInFailure.CodeRefused, pair(server, "K7P4-M9X2"))
        assertEquals(SignInFailure.CodeIncomplete, pair(server, "K7P4"))
        assertEquals(SignInFailure.Address, pair(" ", "K7P4-M9X2"))
        status = 503
        assertEquals(SignInFailure.Unavailable, pair(server, "K7P4-M9X2"))
        controller.handleScannedQrPayload("https://music.example.com/song", "Pixel 9")
        assertEquals(SignInFailure.CodeUnreadable, controller.state.value.failure)
        controller.forgetFailure()
        assertNull(controller.state.value.failure)
    }

    /** A server that holds its answer to the code [held] until [letGo]. */
    private class SlowServer(private val held: String, private val status: Int) {
        val arrived = CountDownLatch(1)
        val letGo = CountDownLatch(1)
        val asked = CopyOnWriteArrayList<String>()
        val controller = DevicePairingController(
            SoulbeetApiClient(OkHttpClient.Builder().addInterceptor(Interceptor(::answer)).build()),
        )

        private fun answer(chain: Interceptor.Chain): Response {
            val sent = Buffer().also { chain.request().body?.writeTo(it) }.readUtf8()
            val code = JSONObject(sent).getString("manual_code")
            asked += code
            val slow = code == held
            if (slow) {
                arrived.countDown()
                letGo.await(10, TimeUnit.SECONDS)
            }
            return Response.Builder()
                .request(chain.request())
                .protocol(Protocol.HTTP_1_1)
                .code(if (slow) status else 503)
                .message("x")
                .body(SESSION.toResponseBody("application/json".toMediaType()))
                .build()
        }
    }

    @Test
    fun aLateFailureSaysNothingAboutTheNextCode() = runTest {
        val slow = SlowServer("AAAA-AAAA", status = 409)
        val controller = slow.controller
        controller.openSheet()
        val first = launch { controller.redeemManualCode(SERVER, "AAAA-AAAA", "Pixel 9") }
        runCurrent()
        slow.arrived.await(10, TimeUnit.SECONDS)
        // A second press while it works sends nothing.
        controller.redeemManualCode(SERVER, "AAAA-AAAA", "Pixel 9")
        assertEquals(listOf("AAAA-AAAA"), slow.asked)
        assertTrue(controller.state.value.isRedeeming)

        controller.closeSheet()
        controller.openSheet()
        slow.letGo.countDown()
        first.join()
        assertEquals(DevicePairingUiState(isSheetOpen = true), controller.state.value)
    }

    @Test
    fun aCodeThatWentThroughAfterTheSheetWasClosedStillCountsUnlessAnotherWasSent() = runTest {
        for (another in listOf(false, true)) {
            val slow = SlowServer("AAAA-AAAA", status = 200)
            val controller = slow.controller
            controller.openSheet()
            val first = async { controller.redeemManualCode(SERVER, "AAAA-AAAA", "Pixel 9") }
            runCurrent()
            slow.arrived.await(10, TimeUnit.SECONDS)
            controller.closeSheet()
            if (another) {
                controller.openSheet()
                controller.redeemManualCode(SERVER, "BBBB-BBBB", "Pixel 9")
                assertEquals(SignInFailure.Unavailable, controller.state.value.failure)
            }
            slow.letGo.countDown()
            assertEquals("another: $another", !another, first.await().isSuccess)
            // The sheet was closed, so this is not the code that stands there.
            assertFalse("another: $another", controller.state.value.codeSpent)
            assertEquals(SignInFailure.Unavailable.takeIf { another }, controller.state.value.failure)
        }
    }

    private companion object {
        const val SERVER = "https://music.example.com"
        const val SESSION = """{"auth_token":"t","auth_kind":"bearer","user_id":"u","username":"mara","role":"user"}"""
    }
}
