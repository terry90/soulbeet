package org.soulbeet.app

import kotlinx.coroutines.runBlocking
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import java.util.concurrent.atomic.AtomicReference

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class AlbumDeleteApiClientTest {

    private fun fakeClient(
        responseJson: String,
        capturedRequest: AtomicReference<Request>,
        capturedBody: AtomicReference<String>,
    ): SoulbeetApiClient {
        val okHttp = OkHttpClient.Builder()
            .addInterceptor { chain ->
                val req = chain.request()
                capturedRequest.set(req)
                val buf = Buffer()
                req.body?.writeTo(buf)
                capturedBody.set(buf.readUtf8())
                Response.Builder()
                    .request(req)
                    .protocol(Protocol.HTTP_1_1)
                    .code(200)
                    .message("OK")
                    .body(responseJson.toResponseBody("application/json; charset=utf-8".toMediaType()))
                    .build()
            }
            .build()
        return SoulbeetApiClient(httpClient = okHttp)
    }

    @Test
    fun dropAlbumWrapsRequestUnderReqKeyAndSendsIdempotencyHeader() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val responseJson = """
            {
              "album_id": "alb-42",
              "album_name": "Midnight LP",
              "deleted_tracks": 8,
              "dropped_discovery_tracks": 0,
              "protected_tracks": 1,
              "blocked_tracks": 0,
              "deleted_song_ids": ["s1", "s2"],
              "protected_song_ids": ["s3"],
              "blocked_song_ids": [],
              "message": "Deleted 8 track(s) from 'Midnight LP'"
            }
        """.trimIndent()

        val client = fakeClient(responseJson, capturedRequest, capturedBody)
        val cfg = PersistedAppConfig(
            serverUrl = "https://soulbeet.example.com",
            authKind = StoredAuthKind.BEARER,
            authToken = "test-jwt",
        )
        val result = client.dropAlbum(
            config = cfg,
            albumId = "alb-42",
            idempotencyKey = "idem-123",
            protectOnly = true,
        ).getOrThrow()

        val req = capturedRequest.get()
        assertNotNull(req)
        assertEquals("POST", req.method)
        assertEquals("/api/curation/drop-album", req.url.encodedPath)
        assertEquals("idem-123", req.header("X-Idempotency-Key"))
        assertEquals("Bearer test-jwt", req.header("Authorization"))

        val envelope = JSONObject(capturedBody.get())
        assertTrue("Payload must wrap DropAlbumRequest under 'req'", envelope.has("req"))
        val inner = envelope.getJSONObject("req")
        assertEquals("alb-42", inner.getString("album_id"))
        assertTrue(inner.getBoolean("confirm_delete"))
        assertTrue(inner.getBoolean("protect_only"))

        assertEquals("alb-42", result.albumId)
        assertEquals("Midnight LP", result.albumName)
        assertEquals(8, result.deletedTracks)
        assertEquals(1, result.protectedTracks)
        assertEquals(listOf("s1", "s2"), result.deletedSongIds)
        assertEquals(listOf("s3"), result.protectedSongIds)
    }

    @Test
    fun fetchAlbumGuardPreviewParsesSnakeCaseResponse() = runBlocking {
        val capturedRequest = AtomicReference<Request>()
        val capturedBody = AtomicReference<String>()
        val responseJson = """
            {
              "album_id": "alb-9",
              "album_name": "Solo Album",
              "artist": "Solo Artist",
              "total_tracks": 4,
              "deletable_tracks": 4,
              "pending_discovery_tracks": 0,
              "protected_tracks": 0,
              "hard_blocked_tracks": 0,
              "deletable_bytes": 104857600,
              "other_listeners": [],
              "own_playlists": ["Favorites"],
              "block_reasons": []
            }
        """.trimIndent()

        val client = fakeClient(responseJson, capturedRequest, capturedBody)
        val cfg = PersistedAppConfig(
            serverUrl = "https://soulbeet.example.com",
            authKind = StoredAuthKind.BEARER,
            authToken = "test-jwt",
        )
        val preview = client.fetchAlbumGuardPreview(
            config = cfg,
            albumId = "alb-9",
            fallbackName = "Fallback",
            fallbackArtist = "Fallback Artist",
        ).getOrThrow()

        val req = capturedRequest.get()
        assertNotNull(req)
        assertEquals("GET", req.method)
        assertEquals("/api/curation/album-guard-preview/alb-9", req.url.encodedPath)
        assertEquals("Bearer test-jwt", req.header("Authorization"))

        assertEquals("alb-9", preview.albumId)
        assertEquals("Solo Album", preview.albumName)
        assertEquals("Solo Artist", preview.artist)
        assertEquals(4, preview.totalTracks)
        assertEquals(4, preview.deletableTracks)
        assertEquals(104857600L, preview.deletableBytes)
        assertEquals(listOf("Favorites"), preview.ownPlaylists)
        assertTrue(preview.isDeleteAll)
        assertFalse(preview.isProtectAll)
        assertFalse(preview.isHardBlocked)
    }
}
