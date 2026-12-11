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
    fun resolvesCollectionAndCommitsPlaylistImportWithExpectedWirePayload() = runTest {
        var commitBody: JSONObject? = null
        val mockHttp = OkHttpClient.Builder()
            .addInterceptor(
                Interceptor { chain ->
                    val path = chain.request().url.encodedPath
                    val responseJson = if (path == "/api/share/resolve") {
                        """
                        {
                          "kind": "collection",
                          "collection_kind": "playlist",
                          "preview": {
                            "platform": "you_tube_music",
                            "source_url": "https://music.youtube.com/playlist?list=PL123",
                            "title": "Late Night Tokyo Jazz",
                            "library_checked": true,
                            "tracks": [
                              {
                                "index": 0,
                                "artist": "Ryo Fukui",
                                "title": "Scenery",
                                "match_status": "in_library",
                                "matched_song_id": "song-1"
                              },
                              {
                                "index": 1,
                                "artist": "Casiopea",
                                "title": "Mint Jams",
                                "match_status": "missing"
                              }
                            ]
                          }
                        }
                        """.trimIndent()
                    } else {
                        val buf = Buffer()
                        chain.request().body?.writeTo(buf)
                        commitBody = JSONObject(buf.readUtf8())
                        """
                        {
                          "batch_id": "batch-1",
                          "playlist_id": "pl-9",
                          "playlist_name": "Tokyo Jazz",
                          "already_in_library": 1,
                          "queued_for_download": 1,
                          "already_running": 0,
                          "refused": 0
                        }
                        """.trimIndent()
                    }
                    Response.Builder()
                        .request(chain.request())
                        .protocol(Protocol.HTTP_1_1)
                        .code(200)
                        .message("OK")
                        .body(responseJson.toResponseBody("application/json".toMediaType()))
                        .build()
                },
            )
            .build()

        val controller = ShareCaptureController(SoulbeetApiClient(mockHttp))
        controller.handleIncomingSharedText(
            "https://music.youtube.com/playlist?list=PL123",
            signedInConfig,
        )

        val collection = controller.state.value.resolved as ResolvedShareUrlUi.Collection
        assertEquals(1, collection.inLibraryCount)
        assertEquals(1, collection.toDownloadCount)

        val commitRes = controller.importCollection(signedInConfig, "Tokyo Jazz", collection)
        assertTrue(commitRes.isSuccess)
        val reqObj = commitBody?.getJSONObject("req")
        assertEquals("create", reqObj?.getJSONObject("target")?.getString("kind"))
        assertEquals("Tokyo Jazz", reqObj?.getJSONObject("target")?.getString("name"))
        assertEquals(2, reqObj?.getJSONArray("tracks")?.length())
        assertFalse(controller.state.value.isOpen)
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
