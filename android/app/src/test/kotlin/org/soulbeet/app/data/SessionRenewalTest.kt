package org.soulbeet.app.data

import android.app.Application
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.SessionRenewal
import java.io.File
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

    @get:Rule val folder = TemporaryFolder()

    private var signingOut = false
    private val renewed = token(now + 30 * 86_400)

    private suspend fun TestScope.authenticated(
        expires: Long = now + 14 * 86_400,
        alwaysRefuse: Boolean = false,
        renewalStatus: Int = 200,
        onSave: () -> Unit = {},
    ): Pair<SoulbeetApiClient, PersistedAppConfig> {
        val data = PreferenceDataStoreFactory.create(scope = backgroundScope) { File(folder.root, "app.preferences_pb") }
        val store = AppPreferencesStore(
            ApplicationProvider.getApplicationContext(),
            {
                if (it == renewed) onSave()
                it
            },
            { it },
            data,
        )
        store.saveSession(session.serverUrl, session.authKind, token(expires), session.username)
        val initial = store.getSnapshot()
        val enrolled = initial.copy(renewalToken = "grant")
        assertTrue(store.renewSession(initial, enrolled))
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        val api = SoulbeetApiClient(
            OkHttpClient.Builder().addInterceptor { chain ->
                val request = chain.request()
                sent.add(request)
                val refresh = request.url.encodedPath.endsWith("/auth/refresh")
                val allowed = refresh || (!alwaysRefuse && request.header("Cookie") == "auth_token=$renewed")
                val body = when {
                    !allowed -> "Invalid token: ExpiredSignature"
                    request.url.encodedPath.endsWith("/pairing/create") ->
                        """{"pairing_id":"id","server_url":"https://music.example.com","qr_uri":"soulbeet://pair?v=1",
                            "manual_code":"0000-0000","ttl_secs":90,"is_cleartext_public_http":false}"""
                    else -> "{}"
                }
                Response.Builder()
                    .request(request)
                    .protocol(Protocol.HTTP_1_1)
                    .code(if (refresh) renewalStatus else if (allowed) 200 else 401)
                    .message("x")
                    .apply { if (refresh) header("Set-Cookie", "auth_token=$renewed; HttpOnly") }
                    .body(body.toResponseBody())
                    .build()
            }.build(),
        )
        api.sessions = SessionRenewal(store, api, { core }, { signingOut })
        return api to enrolled
    }

    @Test
    fun onlyARefusalFromSoulbeetConfirmsTheSessionWasRejected() = runTest {
        val (api, config) = authenticated(expires = now + 60)
        assertTrue(api.sessionRejected(config))
        assertEquals("/home/api/auth/me", sent.single().url.encodedPath)
        assertEquals("GET", sent.single().method)
        assertEquals("auth_token=${config.authToken}", sent.single().header("Cookie"))
        assertNull(sent.single().header("X-Soulbeet-Renewal"))
        for (status in listOf(200, 302, 403, 429, 503)) {
            assertFalse(server(status).sessionRejected(config))
        }
        assertFalse(server(401).sessionRejected(config.copy(offlineOnly = true)))
        assertFalse(server(401).sessionRejected(config.signedOut()))
        val unavailable = SoulbeetApiClient(
            OkHttpClient.Builder().addInterceptor { throw java.io.IOException("No connection") }.build(),
        )
        assertFalse(unavailable.sessionRejected(config))
    }

    @Test
    fun aRefusedReadRetriesOnceWithTheReplacementCookie() = runTest {
        val (api, config) = authenticated()
        assertTrue(api.hasLibraryFolder(config).getOrThrow())
        assertEquals(listOf("folder", "refresh", "folder"), sent.map { it.url.pathSegments.last() })
        assertEquals("auth_token=${config.authToken}", sent.first().header("Cookie"))
        assertEquals("auth_token=$renewed", sent.last().header("Cookie"))
        assertNull(sent.last().header("X-Soulbeet-Renewal"))
    }

    @Test
    fun aSecondUnauthorizedAnswerStopsTheRetryAndDiscardsTheServersText() = runTest {
        val (api, config) = authenticated(alwaysRefuse = true)
        val error = api.fetchGuardPreview(config, "song", "Title", "Artist").exceptionOrNull() as HttpRefusal
        assertEquals("HTTP 401", error.message)
        assertEquals(listOf("GET", "POST", "GET"), sent.map { it.method })
    }

    @Test
    fun aKnownRefusalKeepsTheEndpointStatusWithoutSendingMoreRequests() = runTest {
        val (api, config) = authenticated(alwaysRefuse = true)
        api.hasLibraryFolder(config)
        val before = sent.size
        val failure = api.deletePlaylist(config, "playlist").exceptionOrNull()
        assertTrue(failure is HttpRefusal && failure.status == 401)
        assertEquals(before, sent.size)
    }

    @Test
    fun signingOutRevokesAnOpenCodeWithTheCookieThatCreatedIt() = runTest {
        val (api, config) = authenticated(expires = now - 60)
        val pairing = AccountPairingServer(api, config)
        val code = (pairing.create() as PairingAnswer.Told).value
        signingOut = true
        val answer = pairing.revoke(code.id)
        assertEquals(listOf("refresh", "create", "revoke"), sent.map { it.url.pathSegments.last() })
        assertEquals("auth_token=$renewed", sent.last().header("Cookie"))
        assertTrue(answer is PairingAnswer.Told)
    }

    @Test
    fun cancellingAnImportDuringRenewalPreventsTheWrite() = runTest {
        lateinit var job: Job
        val (api, config) = authenticated(expires = now - 60, onSave = { job.cancel() })
        job = launch { api.commitPlaylistImport(config, PlaylistImportRequest("attempt", "Quiet", "", emptyList())) }
        job.join()
        assertTrue(job.isCancelled)
        assertEquals(listOf("refresh"), sent.map { it.url.pathSegments.last() })
    }

    @Test
    fun anOutageBeforeSendingAnImportLeavesTheReviewEditable() = runTest {
        val (api, config) = authenticated(expires = now - 60, renewalStatus = 503)
        val import = PlaylistImportRequest("attempt", "Quiet", "", emptyList())
        val error = api.commitPlaylistImport(config, import).exceptionOrNull()!!
        assertEquals(listOf("refresh"), sent.map { it.url.pathSegments.last() })
        assertEquals(ImportFailure.UNREACHABLE, ImportFailure.of(error))
    }

    @Test
    fun aRefusedWriteRenewsForTheNextRequestWithoutRepeatingTheMutation() = runTest {
        val (api, config) = authenticated()
        val error = api.deletePlaylist(config, "playlist").exceptionOrNull() as HttpRefusal
        assertEquals("HTTP 401", error.message)
        assertTrue(api.hasLibraryFolder(config).getOrThrow())
        assertEquals(listOf("delete", "refresh", "folder"), sent.map { it.url.pathSegments.last() })
    }

    @Test
    fun aWriteNearExpiryRenewsBeforeSendingAnything() = runTest {
        val (api, config) = authenticated(expires = now + 60)
        api.deletePlaylist(config, "playlist").getOrThrow()
        assertEquals(listOf("refresh", "delete"), sent.map { it.url.pathSegments.last() })
    }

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
    fun aRedirectCannotForwardAnyCredential() = runTest {
        val api = SoulbeetApiClient(OkHttpClient())
        for (renew in listOf(false, true)) {
            ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { listener ->
                val base = "http://127.0.0.1:${listener.localPort}"
                listener.soTimeout = 5000
                val redirect = thread {
                    listener.accept().use { socket ->
                        socket.soTimeout = 5000
                        listener.close()
                        val reader = socket.getInputStream().bufferedReader()
                        while (!reader.readLine().isNullOrEmpty()) Unit
                        if (renew) repeat(2) { reader.read() }
                        val reply = "HTTP/1.1 302 Found\r\nLocation: $base/next\r\nContent-Length: 0\r\n\r\n"
                        socket.getOutputStream().write(reply.toByteArray())
                    }
                }
                val config = session.copy(serverUrl = base, renewalToken = "first")
                val result = if (renew) api.renewSession(config) else api.fetchLyrics(config, "song", null, null)
                redirect.join()
                assertEquals(302, (result.exceptionOrNull() as HttpRefusal).status)
            }
        }
    }
}
