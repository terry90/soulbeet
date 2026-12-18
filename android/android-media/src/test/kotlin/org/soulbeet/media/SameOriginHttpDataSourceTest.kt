package org.soulbeet.media

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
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
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.core.FfiPlaybackSource
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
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
                val err = assertThrows(HttpDataSource.HttpDataSourceException::class.java) {
                    ds.open(
                        DataSpec(
                            Uri.parse("http://127.0.0.1:${originServer.port}/api/navidrome-proxy/rest/stream"),
                        ),
                    )
                }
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
            val err = assertThrows(HttpDataSource.HttpDataSourceException::class.java) {
                ds.open(
                    DataSpec(
                        Uri.parse("http://127.0.0.1:${server.port}/soulbeet/api/navidrome-proxy/rest/stream"),
                    ),
                )
            }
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

    @Test
    fun clearAllPinnedSourcesDropsCachedStreamHeadersImmediately() {
        val resolveCalls = AtomicInteger(0)
        val core = FakeCoreClient().apply {
            playbackSourceHandler = { _, _ ->
                val n = resolveCalls.incrementAndGet()
                FfiPlaybackSource.StreamUrl(
                    url = "https://music.example.com/api/navidrome-proxy/rest/stream?id=1",
                    format = "flac",
                    bitRate = null,
                    headers = listOf(FfiHttpHeader("cookie", "auth_token=session-$n")),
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

        // First open pins session-1; range seek reuses it without re-resolving.
        ds.resolveSoulbeetSource(initial)
        ds.resolveSoulbeetSource(seek)
        assertEquals(1, resolveCalls.get())
        val pinnedBefore = factory.getPinnedSource("song-1") as? FfiPlaybackSource.StreamUrl
        assertEquals("auth_token=session-1", pinnedBefore?.headers?.firstOrNull()?.value)

        // Clearing all pinned sources on logout/reset drops cached StreamUrl.headers immediately.
        factory.clearAllPinnedSources()
        assertEquals(null, factory.getPinnedSource("song-1"))

        // Next seek must re-resolve instead of reusing the dropped session-1 headers.
        ds.resolveSoulbeetSource(seek)
        assertEquals(2, resolveCalls.get())
        val pinnedAfter = factory.getPinnedSource("song-1") as? FfiPlaybackSource.StreamUrl
        assertEquals("auth_token=session-2", pinnedAfter?.headers?.firstOrNull()?.value)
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
}
