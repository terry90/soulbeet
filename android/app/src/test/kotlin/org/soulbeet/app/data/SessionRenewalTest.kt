package org.soulbeet.app.data

import android.app.Application
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.net.InetAddress
import java.net.ServerSocket
import java.util.Base64
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class SessionRenewalTest {
    private val now = System.currentTimeMillis() / 1000

    private fun token(exp: Long, user: String = "12"): String {
        val claims = """{"sub":"$user","exp":$exp}"""
        return "header." + Base64.getUrlEncoder().withoutPadding().encodeToString(claims.toByteArray()) + ".signature"
    }

    private val session = PersistedAppConfig(
        serverUrl = "https://music.example.com/home/",
        authKind = StoredAuthKind.COOKIE,
        authToken = token(now + 600),
        username = "mara",
    )

    private val sent = mutableListOf<Request>()

    private fun server(status: Int = 200, access: String? = null, renewal: String? = null) =
        SoulbeetApiClient(
            OkHttpClient.Builder().addInterceptor { chain ->
                sent.add(chain.request())
                if (chain.request().url.encodedPath.endsWith("/auth/refresh")) {
                    assertTrue(chain.call().timeout().timeoutNanos() in 1L..TimeUnit.SECONDS.toNanos(8))
                }
                Response.Builder()
                    .request(chain.request())
                    .protocol(Protocol.HTTP_1_1)
                    .code(status)
                    .message("x")
                    .apply {
                        if (access != null) header("Set-Cookie", "auth_token=$access; HttpOnly")
                        if (renewal != null) header("X-Soulbeet-Renewal", renewal)
                    }
                    .body("""{"message":"Invalid token: ExpiredSignature"}""".toResponseBody())
                    .build()
            }.build(),
        )

    @Test
    fun firstRegistrationCanReturnTheSameCookieAndLaterRenewAnExpiredSession() = runTest {
        val enrollment = "ab".repeat(32)
        val enrolled = server(access = session.authToken, renewal = enrollment).renewSession(session, enrollment).getOrThrow()
        assertEquals(session.copy(renewalToken = enrollment), enrolled)
        assertEquals(enrollment, sent.single().header("X-Soulbeet-Enrollment"))
        assertEquals("POST", sent.single().method)
        assertEquals("/home/api/auth/refresh", sent.single().url.encodedPath)
        assertEquals("Bearer ${session.authToken}", sent.single().header("Authorization"))
        assertNull(sent.single().header("Cookie"))
        assertEquals("renewable", sent.single().header("X-Soulbeet-Session"))
        assertNull(sent.single().header("X-Soulbeet-Renewal"))

        val expired = enrolled.copy(authKind = StoredAuthKind.BEARER, authToken = token(now - 3600))
        val api = server(access = token(now + 7200), renewal = "second")
        val renewed = api.renewSession(expired, enrollment).getOrThrow()
        assertEquals(expired.copy(authToken = token(now + 7200), renewalToken = "second"), renewed)
        assertEquals("Bearer ${expired.authToken}", sent.last().header("Authorization"))
        assertEquals(enrollment, sent.last().header("X-Soulbeet-Renewal"))
        assertNull(sent.last().header("X-Soulbeet-Enrollment"))
        api.fetchLyrics(renewed, "song", null, null)
        assertNull(sent.last().header("X-Soulbeet-Renewal"))
        assertNull(sent.last().header("X-Soulbeet-Session"))
        assertNull(sent.last().header("X-Soulbeet-Enrollment"))
        api.logout(renewed)
        assertEquals("/home/api/auth/logout", sent.last().url.encodedPath)
        assertEquals("second", sent.last().header("X-Soulbeet-Renewal"))
        assertNull(sent.last().header("X-Soulbeet-Enrollment"))
    }

    @Test
    fun cookieOnlyServersCanRenewWithoutErasingAnExistingRenewalToken() = runTest {
        val api = server(access = token(now + 3600))
        val enrollment = "cd".repeat(32)
        val legacy = session.copy(renewalToken = "")
        assertEquals("", api.renewSession(legacy, enrollment).getOrThrow().renewalToken)
        assertEquals(enrollment, sent.single().header("X-Soulbeet-Enrollment"))
        assertEquals("first", api.renewSession(session.copy(renewalToken = "first")).getOrThrow().renewalToken)
    }

    @Test
    fun invalidResponsesCannotReplaceTheAccountOrExtendTheSessionWithAStaleToken() = runTest {
        val enrolled = session.copy(renewalToken = "first")
        for (access in listOf(null, "broken", token(now + 1000, "13"), token(now + 400), enrolled.authToken)) {
            assertTrue(server(access = access).renewSession(enrolled).isFailure)
        }
        assertEquals(now + 600, session.sessionExpiresAtSeconds())
        assertNull(session.copy(authToken = "api-key").sessionExpiresAtSeconds())
    }

    @Test
    fun refusalsReportTheHttpStatusWithoutLeakingTheServersMessage() = runTest {
        for (status in listOf(401, 403, 429, 503)) {
            val api = server(status)
            for (result in listOf(api.renewSession(session), api.fetchLyrics(session, "song", null, null))) {
                val error = result.exceptionOrNull() as HttpRefusal
                assertEquals(status, error.status)
                assertEquals("HTTP $status", error.message)
            }
        }
    }

    @Test
    fun aRedirectCannotForwardTheRenewalToken() = runTest {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { listener ->
            val base = "http://127.0.0.1:${listener.localPort}"
            listener.soTimeout = 5000
            val redirect = thread {
                listener.accept().use { socket ->
                    socket.soTimeout = 5000
                    listener.close()
                    val reader = socket.getInputStream().bufferedReader()
                    while (!reader.readLine().isNullOrEmpty()) Unit
                    reader.read()
                    reader.read()
                    val reply = "HTTP/1.1 302 Found\r\nLocation: $base/next\r\nContent-Length: 0\r\n\r\n"
                    socket.getOutputStream().write(reply.toByteArray())
                }
            }
            val result = SoulbeetApiClient(OkHttpClient()).renewSession(session.copy(serverUrl = base, renewalToken = "first"))
            redirect.join()
            assertEquals(302, (result.exceptionOrNull() as HttpRefusal).status)
        }
    }
}
