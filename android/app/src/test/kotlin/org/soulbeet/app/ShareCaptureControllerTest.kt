package org.soulbeet.app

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
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ShareCaptureControllerTest {

    private val signedInConfig = PersistedAppConfig(
        serverUrl = "https://music.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "bearer-tok",
        username = "alice",
    )

    @Test
    fun signedOutShareDefersUntilSignInThenResolvesTrack() = runTest {
        val mockHttp = OkHttpClient.Builder()
            .addInterceptor(
                Interceptor { chain ->
                    val body = """
                        {
                          "kind": "track",
                          "platform": "spotify",
                          "source_url": "https://open.spotify.com/track/2VEZx7NWsZ1D0eJ4uv5Fym",
                          "artist": "Daft Punk",
                          "title": "Digital Love",
                          "album": "Discovery",
                          "duration_s": 301,
                          "already_owned_song_id": null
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

        val controller = ShareCaptureController(SoulbeetApiClient(mockHttp))
        val signedOutConfig = PersistedAppConfig()

        controller.handleIncomingSharedText(
            "Listen: https://open.spotify.com/track/2VEZx7NWsZ1D0eJ4uv5Fym",
            signedOutConfig,
        )
        assertFalse(controller.state.value.isOpen)
        assertNotNull(controller.state.value.pendingSharedTextWhileSignedOut)

        controller.consumePendingAfterSignIn(signedInConfig)
        assertTrue(controller.state.value.isOpen)
        assertNull(controller.state.value.pendingSharedTextWhileSignedOut)
        val resolved = controller.state.value.resolved as ResolvedShareUrlUi.Track
        assertEquals("Daft Punk", resolved.artist)
        assertEquals("Digital Love", resolved.title)
        assertEquals(301L, resolved.durationSecs)
    }

    @Test
    fun aSharedSongIsAddedForNobodyWhoWaitsToHearIt() = runTest {
        var sent = JSONObject()
        val mockHttp = OkHttpClient.Builder()
            .addInterceptor(
                Interceptor { chain ->
                    val body = Buffer().also { chain.request().body!!.writeTo(it) }.readUtf8()
                    sent = JSONObject(body).getJSONObject("req")
                    val answer = """{"request_id": "r", "status": {"kind": "started", "batch_id": "b", "job_id": "j", "backend_ids": []}}"""
                    Response.Builder()
                        .request(chain.request())
                        .protocol(Protocol.HTTP_1_1)
                        .code(200)
                        .message("OK")
                        .body(answer.toResponseBody("application/json".toMediaType()))
                        .build()
                },
            )
            .build()
        val song = ResolvedShareUrlUi.Track("spotify", "https://open.spotify.com/track/1", "Hollow Pines", "Moth Lantern")
        val added = ShareCaptureController(SoulbeetApiClient(mockHttp)).addTrackToLibrary(signedInConfig, song) { false }
        assertTrue(added?.isSuccess == true)
        assertEquals(false, sent.opt("play_now"))
    }

    @Test
    fun offlineModeShowsFriendlyErrorWithoutNetworkCall() = runTest {
        var calls = 0
        val mockHttp = OkHttpClient.Builder()
            .addInterceptor(
                Interceptor { chain ->
                    calls++
                    chain.proceed(chain.request())
                },
            )
            .build()

        val controller = ShareCaptureController(SoulbeetApiClient(mockHttp))
        controller.handleIncomingSharedText(
            "https://open.spotify.com/track/123",
            signedInConfig.copy(offlineOnly = true),
        )
        assertEquals(0, calls)
        assertTrue(controller.state.value.isOpen)
        assertTrue(controller.state.value.isOfflineError)
    }

    @Test
    fun extractFallbackSearchQueryStripsUrlsCleanly() {
        assertEquals(
            "Daft Punk Digital Love",
            ShareCaptureController.extractFallbackSearchQuery(
                "Daft Punk Digital Love https://open.spotify.com/track/2VEZx7NWsZ1D0eJ4uv5Fym",
            ),
        )
        assertEquals(
            "",
            ShareCaptureController.extractFallbackSearchQuery("https://example.com/private"),
        )
    }
}
