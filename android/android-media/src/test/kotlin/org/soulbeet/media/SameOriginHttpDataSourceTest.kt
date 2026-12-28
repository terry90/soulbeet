package org.soulbeet.media

import android.app.Application
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSourceUtil
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.source.LoadEventInfo
import androidx.media3.exoplayer.source.MediaLoadData
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy.LoadErrorInfo
import androidx.test.core.app.ApplicationProvider
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.corebindings.CoreClient
import java.io.BufferedReader
import java.io.EOFException
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.net.SocketTimeoutException
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SameOriginHttpDataSourceTest {

    private data class CapturedRequest(
        val path: String,
        val headers: Map<String, String>,
    )

    private class TinyHttpServer(
        private val handler: (CapturedRequest) -> ByteArray,
    ) : AutoCloseable {
        private val socket = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
        val port: Int = socket.localPort
        val requests = CopyOnWriteArrayList<CapturedRequest>()

        private val worker = thread(isDaemon = true, name = "tiny-http-$port") {
            while (!socket.isClosed) {
                val client = runCatching { socket.accept() }.getOrNull() ?: break
                runCatching {
                    client.use { s ->
                        val reader = BufferedReader(InputStreamReader(s.getInputStream()))
                        val requestLine = reader.readLine() ?: return@use
                        val path = requestLine.split(" ").getOrNull(1).orEmpty()
                        val headers = LinkedHashMap<String, String>()
                        while (true) {
                            val line = reader.readLine() ?: break
                            if (line.isEmpty()) break
                            val sep = line.indexOf(':')
                            if (sep > 0) {
                                headers[line.substring(0, sep).trim().lowercase()] =
                                    line.substring(sep + 1).trim()
                            }
                        }
                        val captured = CapturedRequest(path, headers)
                        requests.add(captured)
                        val responseBytes = handler(captured)
                        s.getOutputStream().write(responseBytes)
                        s.getOutputStream().flush()
                    }
                }
            }
        }

        override fun close() {
            runCatching { socket.close() }
            worker.join(1_000L)
        }
    }

    @Test
    fun sameOriginRedirectPreservesAuthHeadersAndStreamsRangeBody() {
        val payload = "0123456789abcdef".toByteArray()
        TinyHttpServer { req ->
            when (req.path) {
                "/api/navidrome-proxy/rest/stream" -> (
                    "HTTP/1.1 302 Found\r\n" +
                        "Location: /api/navidrome-proxy/rest/stream-final\r\n" +
                        "Content-Length: 0\r\n" +
                        "Connection: close\r\n\r\n"
                    ).toByteArray()
                "/api/navidrome-proxy/rest/stream-final" -> {
                    val range = req.headers["range"]
                    val slice = if (range == "bytes=4-") payload.copyOfRange(4, payload.size) else payload
                    val status = if (range != null) "206 Partial Content" else "200 OK"
                    val rangeHdr = if (range != null) {
                        "Content-Range: bytes 4-${payload.size - 1}/${payload.size}\r\n"
                    } else {
                        ""
                    }
                    (
                        "HTTP/1.1 $status\r\n" +
                            "Content-Type: audio/flac\r\n" +
                            rangeHdr +
                            "Content-Length: ${slice.size}\r\n" +
                            "Connection: close\r\n\r\n"
                        ).toByteArray() + slice
                }
                else -> "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()
            }
        }.use { server ->
            val ds = SameOriginHttpDataSource.Factory().createDataSource()
            ds.setRequestProperty("Cookie", "auth_token=same-origin-tok")
            ds.setRequestProperty("Authorization", "Bearer jwt-same")
            try {
                val spec = DataSpec.Builder()
                    .setUri(Uri.parse("http://127.0.0.1:${server.port}/api/navidrome-proxy/rest/stream"))
                    .setPosition(4L)
                    .build()
                val length = ds.open(spec)
                assertEquals(12L, length)
                val out = ByteArray(12)
                var total = 0
                while (total < out.size) {
                    val n = ds.read(out, total, out.size - total)
                    assertTrue(n > 0)
                    total += n
                }
                assertArrayEquals("456789abcdef".toByteArray(), out)
            } finally {
                ds.close()
            }

            assertEquals(2, server.requests.size)
            for (req in server.requests) {
                assertEquals("auth_token=same-origin-tok", req.headers["cookie"])
                assertEquals("Bearer jwt-same", req.headers["authorization"])
            }
        }
    }

    @Test
    fun crossOriginRedirectIsBlockedBeforeSendingCookieOrAuthorization() {
        TinyHttpServer { _ ->
            "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nleak".toByteArray()
        }.use { foreignServer ->
            TinyHttpServer { _ ->
                (
                    "HTTP/1.1 302 Found\r\n" +
                        "Location: http://127.0.0.1:${foreignServer.port}/steal\r\n" +
                        "Content-Length: 0\r\n" +
                        "Connection: close\r\n\r\n"
                    ).toByteArray()
            }.use { originServer ->
                val ds = SameOriginHttpDataSource.Factory().createDataSource()
                ds.setRequestProperty("Cookie", "auth_token=secret-cookie")
                ds.setRequestProperty("Authorization", "Bearer secret-jwt")
                val err = assertThrows(StreamPolicyException::class.java) {
                    ds.open(
                        DataSpec(
                            Uri.parse("http://127.0.0.1:${originServer.port}/api/navidrome-proxy/rest/stream"),
                        ),
                    )
                }
                assertNoRecovery(err)
                assertNotNull(err.message)
                assertTrue(err.message!!.contains("cross-origin", ignoreCase = true))
                assertTrue(err.message!!.contains("http://127.0.0.1:${originServer.port}"))
                assertTrue(err.message!!.contains("http://127.0.0.1:${foreignServer.port}"))
                assertEquals(1, originServer.requests.size)
                assertEquals(
                    "Foreign server must never receive a redirected request or auth headers",
                    0,
                    foreignServer.requests.size,
                )
            }
        }
    }

    @Test
    fun sameOriginRedirectLeavingTheProxyPathIsBlockedBeforeSendingCookieOrAuthorization() {
        TinyHttpServer { req ->
            when (req.path) {
                "/soulbeet/api/navidrome-proxy/rest/stream" -> (
                    "HTTP/1.1 302 Found\r\n" +
                        "Location: /navidrome/rest/stream\r\n" +
                        "Content-Length: 0\r\n" +
                        "Connection: close\r\n\r\n"
                    ).toByteArray()
                else -> "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nleak".toByteArray()
            }
        }.use { server ->
            val ds = SameOriginHttpDataSource.Factory().createDataSource()
            ds.setRequestProperty("Cookie", "auth_token=secret-cookie")
            ds.setRequestProperty("Authorization", "Bearer secret-jwt")
            val err = assertThrows(StreamPolicyException::class.java) {
                ds.open(
                    DataSpec(
                        Uri.parse("http://127.0.0.1:${server.port}/soulbeet/api/navidrome-proxy/rest/stream"),
                    ),
                )
            }
            assertNoRecovery(err)
            assertNotNull(err.message)
            assertTrue(err.message!!.contains("outside the Soulbeet proxy"))
            assertEquals(
                "Co-hosted service must never receive a redirected request or auth headers",
                listOf("/soulbeet/api/navidrome-proxy/rest/stream"),
                server.requests.map { it.path },
            )
        }
    }

    @Test
    fun proxyServerBaseIsTheOriginAndPathBeforeTheProxySegment() {
        assertEquals(
            "https://apps.example.com/soulbeet",
            SameOriginHttpDataSource.proxyServerBase(
                "https://apps.example.com/soulbeet/api/navidrome-proxy/rest/stream?id=1".toHttpUrl(),
            ),
        )
        assertEquals(
            "http://127.0.0.1:8080/",
            SameOriginHttpDataSource.proxyServerBase(
                "http://127.0.0.1:8080/api/navidrome-proxy/rest/stream".toHttpUrl(),
            ),
        )
        assertNull(
            SameOriginHttpDataSource.proxyServerBase(
                "https://apps.example.com/navidrome/rest/stream".toHttpUrl(),
            ),
        )
        assertNull(
            SameOriginHttpDataSource.proxyServerBase(
                "https://apps.example.com/soulbeet/api/navidrome-proxy-evil/rest/stream".toHttpUrl(),
            ),
        )
    }

    private fun loadErrorInfo(error: HttpDataSource.HttpDataSourceException) =
        LoadErrorInfo(LoadEventInfo(1L, error.dataSpec, 0L), MediaLoadData(C.DATA_TYPE_MEDIA), error, 1)

    private fun assertNoRecovery(error: StreamPolicyException) {
        assertEquals(PlaybackException.ERROR_CODE_IO_NO_PERMISSION, error.reason)
        assertEquals(C.TIME_UNSET, PlaybackErrorPolicy.getRetryDelayMsFor(loadErrorInfo(error)))
        val playback = PlaybackException("Stream refused", error, error.reason)
        for (online in listOf(true, false)) {
            val failure = playbackFailureOf(playback, offlineOnly = false, online = online)
            assertFalse(PlaybackErrorPolicy.shouldRetry(failure))
            assertFalse(PlaybackErrorPolicy.shouldSkipToCachedTrack(playback, failure, offline = !online))
        }
    }

    @Test
    fun invalidRedirectDoesNotExposeTheLocationOrEnterNetworkRecovery() {
        TinyHttpServer {
            ("HTTP/1.1 302 Found\r\nLocation: https://bad host/path?token=redact-me\r\n" +
                "Content-Length: 0\r\nConnection: close\r\n\r\n").toByteArray()
        }.use { server ->
            val ds = SameOriginHttpDataSource.Factory().createDataSource()
            val uri = Uri.parse("http://127.0.0.1:${server.port}/api/navidrome-proxy/rest/stream")
            try {
                val error = assertThrows(StreamPolicyException::class.java) { ds.open(DataSpec(uri)) }
                assertNoRecovery(error)
                assertFalse(error.message.orEmpty().contains("redact-me"))
            } finally {
                ds.close()
            }
        }
    }

    @Test
    fun networkTimeoutStillRetriesAndAllowsCachedTracks() {
        val exception = HttpDataSource.HttpDataSourceException.createForIOException(
            SocketTimeoutException(),
            DataSpec(SoulbeetDataSourceFactory.trackUri("song-1")),
            HttpDataSource.HttpDataSourceException.TYPE_OPEN,
        )
        val playback = PlaybackException("Timed out", exception, exception.reason)
        assertTrue(PlaybackErrorPolicy.getRetryDelayMsFor(loadErrorInfo(exception)) >= 0L)
        val failure = playbackFailureOf(playback, offlineOnly = false, online = true)
        assertTrue(PlaybackErrorPolicy.shouldRetry(failure))
        assertTrue(PlaybackErrorPolicy.shouldSkipToCachedTrack(playback, failure, offline = false))
    }

    private fun rangeServer() = TinyHttpServer { req ->
        val response = if (req.headers["range"] == "bytes=4-") {
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-5/6\r\n" +
                "Content-Length: 2\r\nConnection: close\r\n\r\nef"
        } else {
            "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef"
        }
        response.toByteArray()
    }

    private fun chunkedServer() = TinyHttpServer {
        ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n" +
            "2\r\nab\r\n4\r\ncdef\r\n0\r\n\r\n").toByteArray()
    }

    private fun TinyHttpServer.streamCore() = FakeCoreClient().apply {
        val url = "http://127.0.0.1:$port/api/navidrome-proxy/rest/stream?id=song-1&format=opus"
        val headers = listOf(FfiHttpHeader("authorization", "Bearer test"))
        playbackSourceHandler = { _, _ -> FfiPlaybackSource.StreamUrl(url, "opus", 160u, headers) }
        playbackSessionHeadersHandler = { headers }
    }

    private fun DataSource.assertRead(spec: DataSpec, expected: String, length: Long = expected.length.toLong()) {
        try {
            assertEquals(length, open(spec))
            assertArrayEquals(expected.toByteArray(), DataSourceUtil.readToEnd(this))
        } finally {
            close()
        }
    }

    class RecoveringApp : Application(), PlaybackSessionRecovery {
        lateinit var recover: (CoreClient, String, List<FfiHttpHeader>) -> Boolean

        override suspend fun recoverPlaybackSession(core: CoreClient, url: String, rejected: List<FfiHttpHeader>) =
            recover(core, url, rejected)
    }

    @Test
    @Config(application = RecoveringApp::class)
    fun aRefusedProxyStreamRestartsOnceAtTheSameByteWithTheRenewedSession() {
        TinyHttpServer { request ->
            if (request.headers["authorization"] == "Bearer fresh") {
                ("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-5/6\r\n" +
                    "Content-Length: 2\r\nConnection: close\r\n\r\nef").toByteArray()
            } else {
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()
            }
        }.use { server ->
            val app = ApplicationProvider.getApplicationContext<RecoveringApp>()
            val core = server.streamCore()
            app.recover = { actual, url, rejected ->
                assertTrue(actual === core)
                assertTrue(url.endsWith("/api/navidrome-proxy/rest/stream?id=song-1&format=opus"))
                assertEquals(listOf(FfiHttpHeader("authorization", "Bearer test")), rejected)
                core.playbackSessionHeadersHandler = { listOf(FfiHttpHeader("authorization", "Bearer fresh")) }
                true
            }
            val factory = SoulbeetDataSourceFactory(app, { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1")).subrange(4)
            factory.createDataSource().assertRead(spec, "ef")
            assertEquals(listOf("Bearer test", "Bearer fresh"), server.requests.map { it.headers["authorization"] })
            assertTrue(server.requests.all { it.headers["range"] == "bytes=4-" })
        }
    }

    @Test
    @Config(application = RecoveringApp::class)
    fun noReplayAfterLogoutOfflineOrANavidromeRefusalAndNoLoopAfterASecond401() {
        val unrelated = listOf("direct", "other service", "caller credentials")
        for (case in unrelated + listOf("navidrome", "offline", "logout", "unchanged", "second refusal")) {
            TinyHttpServer {
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()
            }.use { server ->
                val app = ApplicationProvider.getApplicationContext<RecoveringApp>()
                val core = server.streamCore()
                var active: CoreClient? = core
                var checks = 0
                if (case == "direct" || case == "other service") {
                    val headers = if (case == "direct") emptyList() else listOf(FfiHttpHeader("cookie", "other"))
                    core.playbackSourceHandler = { _, _ ->
                        FfiPlaybackSource.StreamUrl("http://127.0.0.1:${server.port}/rest/stream", "opus", 160u, headers)
                    }
                }
                app.recover = { _, _, _ ->
                    checks++
                    if (case != "unchanged") {
                        core.playbackSessionHeadersHandler = { listOf(FfiHttpHeader("authorization", "Bearer fresh")) }
                    }
                    if (case == "offline") core.offlineOnlyFlag = true
                    if (case == "logout") active = null
                    case != "navidrome"
                }
                val source = SoulbeetDataSourceFactory(app, { active }).createDataSource()
                val spec = DataSpec.Builder().setUri(SoulbeetDataSourceFactory.trackUri("song-1")).apply {
                    if (case == "caller credentials") setHttpRequestHeaders(mapOf("Authorization" to "Bearer other"))
                }.build()
                try {
                    assertThrows(HttpDataSource.InvalidResponseCodeException::class.java) { source.open(spec) }
                } finally {
                    source.close()
                }
                assertEquals(case, if (case in unrelated) 0 else 1, checks)
                assertEquals(case, if (case == "second refusal") 2 else 1, server.requests.size)
            }
        }
    }

    @Test
    fun sixSeeksReusingCurrentAndPreloadedAudioMakeNoMoreRequests() {
        assertBufferedSeeksWithPreload("next")
    }

    @Test
    fun preloadingTheSameSongDoesNotEvictItsPlayingOffsetStream() {
        assertBufferedSeeksWithPreload("current")
    }

    private fun assertBufferedSeeksWithPreload(nextId: String) {
        TinyHttpServer { request ->
            val body = if (request.path.endsWith("&timeOffset=31")) "offset" else "abcdef"
            "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n$body".toByteArray()
        }.use { server ->
            val core = FakeCoreClient().apply {
                playbackSourceHandler = { id, _ ->
                    val url = "http://127.0.0.1:${server.port}/rest/stream?id=$id&format=opus"
                    FfiPlaybackSource.StreamUrl(url, "opus", 160u, emptyList())
                }
            }
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val current = DataSpec(SoulbeetDataSourceFactory.trackUri("current"))
            val next = DataSpec(SoulbeetDataSourceFactory.trackUri(nextId))
            factory.setTimeOffsetOverride("current", 31)
            val active = factory.createDataSource()
            active.assertRead(current, "offset")
            factory.createDataSource().assertRead(next, "abcdef")
            assertEquals(2, server.requests.size)
            repeat(6) { index ->
                active.assertRead(current.subrange(index.toLong()), "offset".drop(index))
                // Media3 discards the next period on seek and reopens its header and end probe.
                val preload = factory.createDataSource()
                preload.assertRead(next, "abcdef")
                preload.assertRead(next.subrange(4L), "ef")
            }
            assertEquals(2, server.requests.size)
        }
    }

    @Test
    fun unauthenticatedPlaybackCannotReuseAuthenticatedAudio() {
        rangeServer().use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            factory.createDataSource().assertRead(spec, "abcdef")
            core.playbackSourceHandler = { _, _ ->
                val url = "http://127.0.0.1:${server.port}/api/navidrome-proxy/rest/stream?id=song-1&format=opus"
                FfiPlaybackSource.StreamUrl(url, "opus", 160u, emptyList())
            }
            factory.createDataSource().assertRead(spec, "abcdef")
            assertEquals(2, server.requests.size)
            assertNull(server.requests.last().headers["authorization"])
        }
    }

    @Test
    fun completeStreamServesReplayAndRangesOnlyWhileTheSessionIsValid() {
        rangeServer().use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            factory.createDataSource().assertRead(spec, "abcdef")
            val replay = factory.createDataSource()
            replay.assertRead(spec, "abcdef")
            replay.assertRead(spec.subrange(1L, 3L), "bcd")
            factory.createDataSource().assertRead(spec.subrange(4L), "ef")
            val currentSession = core.playbackSessionHeadersHandler
            core.playbackSessionHeadersHandler = { emptyList() }
            assertNoRecovery(assertThrows(StreamPolicyException::class.java) {
                replay.assertRead(spec.subrange(4L), "ef")
            })
            assertEquals(1, server.requests.size)
            assertEquals("Bearer test", server.requests.single().headers["authorization"])

            core.playbackSessionHeadersHandler = currentSession
            factory.clearAllPinnedSources()
            replay.assertRead(spec, "abcdef")
            assertEquals(2, server.requests.size)
        }
    }

    @Test
    fun resumingAfterABufferedPrefixRechecksOfflineModeAndAuthenticationBeforeRequestingMoreBytes() {
        rangeServer().use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            fun readPrefix(then: (DataSource) -> Unit) {
                val ds = factory.createDataSource()
                try {
                    assertEquals(6L, ds.open(spec))
                    assertArrayEquals("abcd".toByteArray(), DataSourceUtil.readExactly(ds, 4))
                    assertEquals(1, server.requests.size)
                    then(ds)
                } finally {
                    ds.close()
                }
            }

            readPrefix {}
            assertNull(server.requests.single().headers["range"])
            assertEquals("Bearer test", server.requests.single().headers["authorization"])
            readPrefix { replay ->
                core.setOfflineOnly(true)
                assertThrows(OfflineTrackUnavailableException::class.java) { replay.read(ByteArray(2), 0, 2) }
            }
            assertEquals(1, server.requests.size)

            core.setOfflineOnly(false)
            readPrefix { replay ->
                core.playbackSessionHeadersHandler = { listOf(FfiHttpHeader("cookie", "auth_token=renewed")) }
                assertArrayEquals("ef".toByteArray(), DataSourceUtil.readToEnd(replay))
            }
            assertEquals(2, server.requests.size)
            val resumed = server.requests.last().headers
            assertEquals("bytes=4-", resumed["range"])
            assertNull(resumed["authorization"])
            assertEquals("auth_token=renewed", resumed["cookie"])
        }
    }

    @Test
    fun directSeekUsesContentRangeWhenChunkedResponseOmitsContentLength() {
        TinyHttpServer { request ->
            if (request.headers["range"] == "bytes=4-") {
                ("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-5/6\r\n" +
                    "Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n2\r\nef\r\n0\r\n\r\n").toByteArray()
            } else {
                "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef".toByteArray()
            }
        }.use { server ->
            val core = FakeCoreClient().apply {
                playbackSourceHandler = { _, _ ->
                    FfiPlaybackSource.StreamUrl("http://127.0.0.1:${server.port}/rest/stream", "opus", 160u, emptyList())
                }
            }
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            val stream = factory.createDataSource()
            try {
                assertEquals(6L, stream.open(spec))
                DataSourceUtil.readExactly(stream, 2)
            } finally {
                stream.close()
            }
            stream.assertRead(spec.subrange(4L), "ef")
            assertEquals(listOf(null, "bytes=4-"), server.requests.map { it.headers["range"] })
        }
    }

    @Test
    fun aShortRangeCannotSilentlyCutOffTheBufferedEndOfTheSong() {
        TinyHttpServer { request ->
            val (range, data) = when (request.headers["range"]) {
                "bytes=4-" -> "4-5" to "ef"
                "bytes=2-3" -> "2-2" to "c"
                else -> "0-5" to "abcdef"
            }
            ("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes $range/6\r\n" +
                "Content-Length: ${data.length}\r\nConnection: close\r\n\r\n$data").toByteArray()
        }.use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            val stream = factory.createDataSource()
            try {
                stream.open(spec)
                DataSourceUtil.readExactly(stream, 2)
                stream.close()
                stream.assertRead(spec.subrange(4L), "ef")
                stream.open(spec)
                assertThrows(EOFException::class.java) { DataSourceUtil.readToEnd(stream) }
                assertEquals("bytes=2-3", server.requests.last().headers["range"])
            } finally {
                stream.close()
            }
        }
    }

    @Test
    fun aSeekFillsOnlyTheHoleBeforeAnAlreadyReadEndProbe() {
        val total = 160_000
        val bytes = ByteArray(total) { (it % 239).toByte() }
        TinyHttpServer { request ->
            val range = request.headers["range"]?.removePrefix("bytes=")
            val start = range?.substringBefore('-')?.toInt() ?: 0
            val end = range?.substringAfter('-')?.toIntOrNull() ?: total - 1
            val status = if (range == null) "200 OK" else "206 Partial Content"
            val contentRange = if (range == null) "" else "Content-Range: bytes $start-$end/$total\r\n"
            ("HTTP/1.1 $status\r\n$contentRange" +
                "Content-Length: ${end - start + 1}\r\nConnection: close\r\n\r\n").toByteArray() +
                bytes.copyOfRange(start, end + 1)
        }.use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            val stream = factory.createDataSource()
            try {
                assertEquals(total.toLong(), stream.open(spec))
                assertArrayEquals(bytes.copyOfRange(0, 2048), DataSourceUtil.readExactly(stream, 2048))
                stream.close()
                stream.open(spec.subrange(140_000L))
                assertArrayEquals(bytes.copyOfRange(140_000, total), DataSourceUtil.readToEnd(stream))
                stream.close()
                assertEquals(total.toLong(), stream.open(spec))
                assertArrayEquals(bytes, DataSourceUtil.readToEnd(stream))
            } finally {
                stream.close()
            }
            assertEquals(listOf(null, "bytes=140000-", "bytes=2048-139999"), server.requests.map { it.headers["range"] })
        }
    }

    @Test
    fun timeOffsetTranscodeNeverReusesBytesFromTheFullSong() {
        TinyHttpServer { request ->
            val body = if (request.path.endsWith("&timeOffset=114")) "offset" else "abcdef"
            "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n$body".toByteArray()
        }.use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            factory.createDataSource().assertRead(spec, "abcdef")
            factory.setTimeOffsetOverride("song-1", 114)
            factory.createDataSource().assertRead(spec, "offset")
            factory.createDataSource().assertRead(spec, "abcdef")
            assertEquals(2, server.requests.size)
            assertEquals(server.requests.first().path + "&timeOffset=114", server.requests[1].path)
        }
    }

    @Test
    fun chunkedStreamHasKnownLengthAndLocalRangesAfterEndOfInput() {
        chunkedServer().use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            factory.createDataSource().assertRead(spec, "abcdef", C.LENGTH_UNSET.toLong())
            val replay = factory.createDataSource()
            replay.assertRead(spec, "abcdef")
            replay.assertRead(spec.subrange(2L), "cdef")
            assertEquals(1, server.requests.size)
        }
    }

    @Test
    fun anInProgressOffsetTranscodeCanOnlySeekWithinRetainedSamples() {
        chunkedServer().use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            factory.setTimeOffsetOverride("song-1", 31)
            val ds = factory.createDataSource()
            try {
                ds.open(spec)
                assertNull(factory.enableBufferedSeeks("different", 180_000L))
                assertNull(factory.enableBufferedSeeks("song-1", 0L))
                assertEquals(149_000L, factory.enableBufferedSeeks("song-1", 180_000L))
                assertTrue(factory.isSequential("song-1"))
                fun allowed(target: Long, current: Long) =
                    factory.canSeekInPlace("song-1", target, current, 52_080L, 30_000)
                assertTrue(allowed(9_000L, 1_000L))
                assertTrue(allowed(19_000L, 40_000L))
                assertFalse(allowed(9_000L, 19_000L))
                assertFalse(allowed(52_080L, 19_000L))
                assertFalse(allowed(136_000L, 19_000L))
            } finally {
                ds.close()
            }
            factory.setTimeOffsetOverride("song-1", 136)
            assertFalse(factory.isSequential("song-1"))
        }
    }

    @Test
    fun offsetRequestsKeepTranscodeQualityAcrossNetworkChangesUntilNextPlayback() {
        chunkedServer().use { server ->
            var quality: FfiAudioQualityProfile = FfiAudioQualityProfile.CellularOpus160
            var token = "first"
            val core = FakeCoreClient().apply {
                playbackSourceHandler = { id, profile ->
                    val format = if (profile == FfiAudioQualityProfile.LosslessFlac) "raw" else "opus"
                    val url = "http://127.0.0.1:${server.port}/api/navidrome-proxy/rest/stream?id=$id&format=$format"
                    FfiPlaybackSource.StreamUrl(url, format, null, listOf(FfiHttpHeader("authorization", token)))
                }
            }
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core }, { quality })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            fun readPrefix() {
                val period = factory.createDataSource()
                try {
                    assertEquals(C.LENGTH_UNSET.toLong(), period.open(spec))
                    assertArrayEquals("ab".toByteArray(), DataSourceUtil.readExactly(period, 2))
                } finally {
                    period.close()
                }
            }

            readPrefix()
            quality = FfiAudioQualityProfile.LosslessFlac
            token = "renewed"
            factory.setTimeOffsetOverride("song-1", 136)
            readPrefix()
            factory.setTimeOffsetOverride("song-1", 0)
            factory.setTimeOffsetOverride("song-1", 143)
            readPrefix()
            readPrefix()

            assertEquals(
                listOf("opus", "opus&timeOffset=136", "opus&timeOffset=143", "raw"),
                server.requests.map { it.path.substringAfter("format=") },
            )
            assertEquals(listOf("first", "renewed", "renewed", "renewed"), server.requests.map { it.headers["authorization"] })
        }
    }

    @Test
    fun retryingAnOffsetStreamKeepsTheOriginalPrefixAndOnlyRequestsMissingBytes() {
        rangeServer().use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            factory.setTimeOffsetOverride("song-1", 136)
            val first = factory.createDataSource()
            try {
                assertEquals(6L, first.open(spec))
                assertArrayEquals("abcd".toByteArray(), DataSourceUtil.readExactly(first, 4))
            } finally {
                first.close()
            }
            assertFalse(factory.reopenBufferedStream("song-1", 136_000L))
            assertTrue(factory.reopenBufferedStream("song-1", 136_000L, allowPartial = true))
            core.playbackSourceHandler = { _, _ -> error("The active source must stay pinned") }
            factory.createDataSource().assertRead(spec, "abcdef")
            assertEquals(listOf(null, "bytes=4-"), server.requests.map { it.headers["range"] })
            assertTrue(server.requests.all { it.path.endsWith("&timeOffset=136") })
        }
    }

    @Test
    fun reextractingACompletedOffsetStreamUsesTheOriginalBytesAndQuality() {
        chunkedServer().use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            factory.setTimeOffsetOverride("song-1", 31)
            factory.createDataSource().assertRead(spec, "abcdef", C.LENGTH_UNSET.toLong())
            assertFalse(factory.reopenBufferedStream("song-1", 0L))
            assertTrue(factory.reopenBufferedStream("song-1", 31_000L))
            core.playbackSourceHandler = { _, _ -> error("The active source must stay pinned") }
            val replay = factory.createDataSource()
            replay.assertRead(spec, "abcdef")
            replay.assertRead(spec.subrange(4L), "ef")
            assertTrue(server.requests.single().path.endsWith("&timeOffset=31"))
        }
    }

    @Test
    fun closingChunkedStreamBeforeEndOfInputRequiresANewRequest() {
        chunkedServer().use { server ->
            val core = server.streamCore()
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            val partial = factory.createDataSource()
            try {
                assertEquals(C.LENGTH_UNSET.toLong(), partial.open(spec))
                assertEquals(1, partial.read(ByteArray(1), 0, 1))
            } finally {
                partial.close()
            }
            assertFalse(factory.reopenBufferedStream("song-1", 0L))
            assertFalse(factory.reopenBufferedStream("song-1", 0L, allowPartial = true))
            factory.createDataSource().assertRead(spec, "abcdef", C.LENGTH_UNSET.toLong())
            assertEquals(2, server.requests.size)
        }
    }

    @Test
    fun rangeSeekKeepsTheOriginalStreamButUsesTheRenewedSession() {
        rangeServer().use { server ->
            val path = "/api/navidrome-proxy/rest/stream?u=alice&t=&s=&v=1.16.1&c=Soulbeet&f=json&id=song-1&format=raw"
            val url = "http://127.0.0.1:${server.port}$path"
            val core = FakeCoreClient().apply {
                playbackSourceHandler = { _, _ ->
                    FfiPlaybackSource.StreamUrl(url, "flac", null, listOf(FfiHttpHeader("authorization", "Bearer first")))
                }
            }
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val ds = factory.createDataSource()
            val initial = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            try {
                assertEquals(6L, ds.open(initial))
                ds.close()
                val pin = requireNotNull(factory.getPinnedSource("song-1"))
                assertTrue(pin.requiresSession)
                assertTrue((pin.source as FfiPlaybackSource.StreamUrl).headers.isEmpty())
                core.playbackSourceHandler = { _, _ -> error("Seek must keep the original byte layout") }
                core.playbackSessionHeadersHandler = { target ->
                    assertEquals(url, target)
                    listOf(FfiHttpHeader("cookie", "auth_token=renewed"))
                }
                val seek = initial.subrange(4L)
                assertEquals(2L, ds.open(seek))
                ds.close()
                core.playbackSessionHeadersHandler = { emptyList() }
                assertNoRecovery(assertThrows(StreamPolicyException::class.java) { ds.open(seek) })
                core.playbackSessionHeadersHandler = {
                    core.setOfflineOnly(true)
                    emptyList()
                }
                assertThrows(OfflineTrackUnavailableException::class.java) { ds.open(seek) }
            } finally {
                ds.close()
            }
            assertEquals(listOf(path, path), server.requests.map { it.path })
            assertEquals("Bearer first", server.requests.first().headers["authorization"])
            assertNull(server.requests.last().headers["authorization"])
            assertEquals("auth_token=renewed", server.requests.last().headers["cookie"])
            assertEquals("bytes=4-", server.requests.last().headers["range"])
        }
    }

    @Test
    fun offsetTranscodeKeepsItsByteRangesAndRefreshesTheSessionUntilTheNextPlayback() {
        rangeServer().use { server ->
            val path = "/api/navidrome-proxy/rest/stream?u=alice+smith&id=song-1&format=opus&maxBitRate=160"
            val url = "http://127.0.0.1:${server.port}$path"
            val offsetPath = "$path&timeOffset=114"
            val core = FakeCoreClient().apply {
                playbackSourceHandler = { _, _ ->
                    FfiPlaybackSource.StreamUrl(url, "opus", 160u, listOf(FfiHttpHeader("authorization", "Bearer first")))
                }
                playbackSessionHeadersHandler = { target ->
                    assertEquals("$url&timeOffset=114", target)
                    listOf(FfiHttpHeader("cookie", "auth_token=renewed"))
                }
            }
            val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
            val initial = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
            factory.setTimeOffsetOverride("song-1", 114)
            val period = factory.createDataSource()
            try {
                assertEquals(6L, period.open(initial))
                period.close()
                assertEquals(2L, period.open(initial.subrange(4L)))
                period.close()
                assertEquals(6L, period.open(initial))
            } finally {
                period.close()
            }
            assertEquals(1, core.playbackSourceCalls.size)
            assertEquals(listOf(offsetPath, offsetPath, offsetPath), server.requests.map { it.path })
            assertEquals("bytes=4-", server.requests[1].headers["range"])
            for (request in server.requests.drop(1)) {
                assertNull(request.headers["authorization"])
                assertEquals("auth_token=renewed", request.headers["cookie"])
            }

            val replay = factory.createDataSource()
            try {
                assertEquals(6L, replay.open(initial))
            } finally {
                replay.close()
            }
            assertEquals(2, core.playbackSourceCalls.size)
            assertEquals(path, server.requests.last().path)
        }
    }

    @Test
    fun lateResolutionCannotConsumeOrReplaceANewerOffset() {
        val core = FakeCoreClient()
        val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
        val original = factory.createDataSource() as SoulbeetDataSource
        val initial = DataSpec(SoulbeetDataSourceFactory.trackUri("song"))
        val url = "https://music.example.com/rest/stream?id=song&format=opus"
        val source = FfiPlaybackSource.StreamUrl(url, "opus", 160u, emptyList())
        factory.setTimeOffsetOverride("song", 114)
        core.playbackSourceHandler = { _, _ ->
            factory.setTimeOffsetOverride("song", 31)
            core.playbackSourceHandler = { _, _ -> source }
            val newer = factory.createDataSource() as SoulbeetDataSource
            assertEquals("$url&timeOffset=31", newer.resolveSoulbeetSource(initial).second.uri.toString())
            source
        }
        assertEquals("$url&timeOffset=114", original.resolveSoulbeetSource(initial).second.uri.toString())
        val lateProbe = original.resolveSoulbeetSource(initial.subrange(663L))
        assertEquals("$url&timeOffset=114", lateProbe.second.uri.toString())
        val latest = requireNotNull(factory.getPinnedSource("song")).source as FfiPlaybackSource.StreamUrl
        assertEquals("$url&timeOffset=31", latest.url)
    }

    @Test
    fun clearAllPinnedSourcesForcesANewResolutionOnSeek() {
        val core = FakeCoreClient().apply {
            playbackSourceHandler = { _, _ ->
                FfiPlaybackSource.StreamUrl(
                    url = "https://music.example.com/api/navidrome-proxy/rest/stream?id=1",
                    format = "flac",
                    bitRate = null,
                    headers = emptyList(),
                )
            }
        }
        val factory = SoulbeetDataSourceFactory(
            context = ApplicationProvider.getApplicationContext(),
            coreProvider = { core },
        )
        val ds = factory.createDataSource() as SoulbeetDataSource
        val initial = DataSpec(SoulbeetDataSourceFactory.trackUri("song-1"))
        val seek = initial.buildUpon().setPosition(1024L).build()

        ds.resolveSoulbeetSource(initial)
        ds.resolveSoulbeetSource(seek)
        assertEquals(1, core.playbackSourceCalls.size)

        factory.clearAllPinnedSources()
        assertEquals(null, factory.getPinnedSource("song-1"))

        ds.resolveSoulbeetSource(seek)
        assertEquals(2, core.playbackSourceCalls.size)
    }

    @Test
    fun sameOriginHelperChecksSchemeHostAndNormalizedPort() {
        assertTrue(
            SameOriginHttpDataSource.isSameOrigin(
                "https://EXAMPLE.COM:443/a".toHttpUrl(),
                "https://example.com/b".toHttpUrl(),
            ),
        )
        assertTrue(
            SameOriginHttpDataSource.isSameOrigin(
                "http://example.com:80/a".toHttpUrl(),
                "http://example.com/b".toHttpUrl(),
            ),
        )
        assertFalse(
            SameOriginHttpDataSource.isSameOrigin(
                "https://example.com/a".toHttpUrl(),
                "http://example.com/a".toHttpUrl(),
            ),
        )
        assertFalse(
            SameOriginHttpDataSource.isSameOrigin(
                "https://example.com/a".toHttpUrl(),
                "https://other.example.com/a".toHttpUrl(),
            ),
        )
        assertFalse(
            SameOriginHttpDataSource.isSameOrigin(
                "http://example.com:8080/a".toHttpUrl(),
                "http://example.com:8081/a".toHttpUrl(),
            ),
        )
    }

    @Test
    fun mixedCaseHeadersFollowDefaultThenRequestThenDataSpecPrecedence() {
        TinyHttpServer { _ ->
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".toByteArray()
        }.use { server ->
            val factory = SameOriginHttpDataSource.Factory(userAgent = "FallbackAgent/1.0")
            factory.setDefaultRequestProperties(
                mutableMapOf(
                    "Cookie" to "from-default",
                    "Authorization" to "Bearer from-default",
                    "user-agent" to "CustomDefault/1.0",
                ),
            )
            val ds = factory.createDataSource()
            ds.setRequestProperty("cookie", "from-request-properties")
            ds.setRequestProperty("authorization", "Bearer from-request-properties")
            try {
                val spec = DataSpec.Builder()
                    .setUri(Uri.parse("http://127.0.0.1:${server.port}/api/navidrome-proxy/rest/stream"))
                    .setHttpRequestHeaders(mapOf("Cookie" to "from-dataspec"))
                    .build()
                ds.open(spec)
            } finally {
                ds.close()
            }

            assertEquals(1, server.requests.size)
            val headers = server.requests[0].headers
            assertEquals("from-dataspec", headers["cookie"])
            assertEquals("Bearer from-request-properties", headers["authorization"])
            assertEquals("CustomDefault/1.0", headers["user-agent"])
        }
    }

    @Test
    fun invalidStreamUrlDoesNotReportInvalidHttpContentType() {
        val ds = SameOriginHttpDataSource.Factory().createDataSource()
        val err = assertThrows(HttpDataSource.HttpDataSourceException::class.java) {
            ds.open(DataSpec(Uri.parse("ftp://example.com/audio.flac")))
        }
        // Media3 maps (ERROR_CODE_IO_UNSPECIFIED, TYPE_OPEN) to ERROR_CODE_IO_NETWORK_CONNECTION_FAILED.
        assertEquals(PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED, err.reason)
    }

    @Test
    fun aRefusalWithStatus200NamesItsCause() {
        val answers = mapOf(
            "/gone" to ("application/json" to """{"subsonic-response":{"error":{"code":70,"message":"no"}}}"""),
            "/login" to ("text/xml; charset=utf-8" to """<error code="40" message="Wrong password"/>"""),
            "/page" to ("text/html" to "<html>A proxy</html>"),
            "/song" to ("audio/wav" to "sound"),
        )
        TinyHttpServer { req ->
            val (type, body) = answers.getValue(req.path)
            "HTTP/1.1 200 OK\r\nContent-Type: $type\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n$body"
                .toByteArray()
        }.use { server ->
            val factory = SameOriginHttpDataSource.Factory()
            fun open(path: String): Long = AnswerCheckDataSource(factory.createDataSource())
                .open(DataSpec(Uri.parse("http://127.0.0.1:${server.port}$path")))
            for ((path, cause) in mapOf(
                "/gone" to PlaybackFailure.MISSING,
                "/login" to PlaybackFailure.NO_SERVER,
                "/page" to PlaybackFailure.LOAD,
            )) {
                val error = assertThrows(StreamPolicyException::class.java) { open(path) }
                assertEquals(path, cause, error.failure)
            }
            assertEquals(5L, open("/song"))
        }
    }
}
