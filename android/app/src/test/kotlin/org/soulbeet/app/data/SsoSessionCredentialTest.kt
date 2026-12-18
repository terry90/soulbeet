package org.soulbeet.app.data

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiNavidromeCredentials

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class SsoSessionCredentialTest {

    private val context = ApplicationProvider.getApplicationContext<Application>()

    // Robolectric does not provide AndroidKeyStore; test DataStore round-trips with a reversible tag.
    private fun testStore(): AppPreferencesStore = AppPreferencesStore(
        context = context,
        encryptSecret = { if (it.isEmpty()) "" else "test:$it" },
        decryptSecret = { it.removePrefix("test:") },
    )

    @After
    fun tearDown() = runTest {
        testStore().clearSession()
    }

    @Test
    fun appPreferencesStorePreservesEmptySubsonicTokenAcrossColdStartAndFfiConfig() = runTest {
        val store = testStore()
        val ssoNavidrome = FfiNavidromeCredentials(
            baseUrl = "https://apps.example.com/soulbeet/api/navidrome-proxy",
            username = "alice",
            subsonicSalt = "",
            subsonicToken = "",
            apiVersion = "1.16.1",
            clientName = "Soulbeet",
        )

        store.saveSession(
            serverUrl = "https://apps.example.com/soulbeet/",
            authKind = StoredAuthKind.BEARER,
            authToken = "sso-jwt-1",
            username = "alice",
            navidrome = ssoNavidrome,
            role = "user",
        )

        // Fresh AppPreferencesStore instance simulates cold start (UI, Android Auto, WorkManager).
        val coldStartStore = testStore()
        val snapshot = coldStartStore.getSnapshot()
        assertTrue(snapshot.isConfigured)
        assertEquals("https://apps.example.com/soulbeet", snapshot.normalizedServerUrl())
        assertEquals(org.soulbeet.core.FfiSoulbeetAuth.Bearer("sso-jwt-1"), snapshot.toSoulbeetAuth())
        assertEquals(ssoNavidrome, snapshot.navidrome)

        // Also verify real SecretCipher handles empty subsonicSalt/subsonicToken without Keystore.
        val realCipherStore = AppPreferencesStore(context)
        realCipherStore.saveNavidromeCredentials(ssoNavidrome)
        val reloaded = coldStartStore.configFlow.first()
        assertEquals(ssoNavidrome, reloaded.navidrome)

        // clearSession wipes Navidrome credentials and Soulbeet auth completely.
        coldStartStore.clearSession()
        val cleared = coldStartStore.configFlow.first()
        assertNull(cleared.navidrome)
        assertEquals(StoredAuthKind.NONE, cleared.authKind)
        assertEquals("", cleared.authToken)
    }

    @Test
    fun appPreferencesStoreRejectsEmptySubsonicTokenWhenServerUrlIsBlank() = runTest {
        val store = testStore()
        store.clearSession()
        store.saveNavidromeCredentials(
            FfiNavidromeCredentials(
                baseUrl = "https://navidrome.example.com",
                username = "alice",
                subsonicSalt = "",
                subsonicToken = "",
                apiVersion = "1.16.1",
                clientName = "Soulbeet",
            ),
        )

        val loaded = store.configFlow.first()
        assertNull(loaded.navidrome)
    }

    @Test
    fun parseNativeAuthExchangePreservesEmptyTokenNavidromeCredentialsForOidcAndQr() {
        val apiClient = SoulbeetApiClient()
        val payload = JSONObject(
            """
            {
              "auth_token": "jwt-sso-123",
              "auth_kind": "bearer",
              "user_id": "u-1",
              "username": "alice",
              "role": "user",
              "bootstrap": {
                "username": "alice",
                "navidrome": {
                  "base_url": "/api/navidrome-proxy",
                  "username": "alice",
                  "subsonic_salt": "",
                  "subsonic_token": "",
                  "api_version": "1.16.1",
                  "client_name": "Soulbeet"
                }
              }
            }
            """.trimIndent(),
        )

        val parsed = apiClient.parseNativeAuthExchangeResponse(
            normalizedServerBase = "https://apps.example.com/soulbeet",
            obj = payload,
        )
        assertEquals("jwt-sso-123", parsed.authToken)
        assertEquals(StoredAuthKind.BEARER, parsed.authKind)
        val nav = parsed.navidrome
        assertNotNull(nav)
        assertEquals("https://apps.example.com/soulbeet/api/navidrome-proxy", nav!!.baseUrl)
        assertEquals("alice", nav.username)
        assertEquals("", nav.subsonicSalt)
        assertEquals("", nav.subsonicToken)
    }

    @Test
    fun parseNativeAuthExchangePreservesNonEmptySubsonicTokenAndRejectsBlankServerWithEmptyToken() {
        val apiClient = SoulbeetApiClient()
        val tokenPayload = JSONObject(
            """
            {
              "auth_token": "cookie-123",
              "auth_kind": "cookie",
              "username": "bob",
              "bootstrap": {
                "navidrome": {
                  "base_url": "https://nav.example.com",
                  "username": "bob",
                  "subsonic_salt": "salt-9",
                  "subsonic_token": "tok-9"
                }
              }
            }
            """.trimIndent(),
        )
        val parsedToken = apiClient.parseNativeAuthExchangeResponse("", tokenPayload)
        assertEquals(StoredAuthKind.COOKIE, parsedToken.authKind)
        assertEquals("tok-9", parsedToken.navidrome?.subsonicToken)
        assertEquals("salt-9", parsedToken.navidrome?.subsonicSalt)

        val emptyWithoutServer = JSONObject(
            """
            {
              "auth_token": "jwt-1",
              "auth_kind": "bearer",
              "username": "alice",
              "bootstrap": {
                "navidrome": {
                  "base_url": "https://nav.example.com",
                  "username": "alice",
                  "subsonic_salt": "",
                  "subsonic_token": ""
                }
              }
            }
            """.trimIndent(),
        )
        val rejected = apiClient.parseNativeAuthExchangeResponse("", emptyWithoutServer)
        assertNull(rejected.navidrome)
    }

    @Test
    fun appPreferencesStoreRejectsEmptySubsonicTokenForDirectNavidromeAndLoggedOutSessions() = runTest {
        val store = testStore()

        // Active session with a direct (non-proxy) Navidrome URL and empty token returns null.
        store.saveSession(
            serverUrl = "https://apps.example.com/soulbeet",
            authKind = StoredAuthKind.BEARER,
            authToken = "sso-jwt-1",
            username = "alice",
            navidrome = FfiNavidromeCredentials(
                baseUrl = "https://navidrome.example.com",
                username = "alice",
                subsonicSalt = "",
                subsonicToken = "",
                apiVersion = "1.16.1",
                clientName = "Soulbeet",
            ),
            role = "user",
        )
        assertNull(store.configFlow.first().navidrome)

        // Active session with a co-hosted non-proxy subpath and empty token returns null.
        store.saveNavidromeCredentials(
            FfiNavidromeCredentials(
                baseUrl = "https://apps.example.com/navidrome",
                username = "alice",
                subsonicSalt = "",
                subsonicToken = "",
                apiVersion = "1.16.1",
                clientName = "Soulbeet",
            ),
        )
        assertNull(store.configFlow.first().navidrome)

        // Logged-out session (NONE / blank authToken) with proxy URL and empty token returns null.
        store.saveSession(
            serverUrl = "https://apps.example.com/soulbeet",
            authKind = StoredAuthKind.NONE,
            authToken = "",
            username = "alice",
            navidrome = FfiNavidromeCredentials(
                baseUrl = "https://apps.example.com/soulbeet/api/navidrome-proxy",
                username = "alice",
                subsonicSalt = "",
                subsonicToken = "",
                apiVersion = "1.16.1",
                clientName = "Soulbeet",
            ),
            role = "user",
        )
        assertNull(store.configFlow.first().navidrome)

        // Logged-out session with BEARER kind but blank token also returns null.
        store.saveSession(
            serverUrl = "https://apps.example.com/soulbeet",
            authKind = StoredAuthKind.BEARER,
            authToken = "   ",
            username = "alice",
            navidrome = FfiNavidromeCredentials(
                baseUrl = "https://apps.example.com/soulbeet/api/navidrome-proxy",
                username = "alice",
                subsonicSalt = "",
                subsonicToken = "",
                apiVersion = "1.16.1",
                clientName = "Soulbeet",
            ),
            role = "user",
        )
        assertNull(store.configFlow.first().navidrome)
    }

    @Test
    fun parseNativeAuthExchangeRejectsEmptyTokenForDirectNavidromeAndNonProxyPaths() {
        val apiClient = SoulbeetApiClient()
        fun payloadWithBaseUrl(baseUrl: String): JSONObject = JSONObject(
            """
            {
              "auth_token": "jwt-1",
              "auth_kind": "bearer",
              "username": "alice",
              "bootstrap": {
                "navidrome": {
                  "base_url": "$baseUrl",
                  "username": "alice",
                  "subsonic_salt": "",
                  "subsonic_token": ""
                }
              }
            }
            """.trimIndent(),
        )

        // Direct Navidrome URL with empty token returns null even when serverBase is configured.
        assertNull(
            apiClient.parseNativeAuthExchangeResponse(
                normalizedServerBase = "https://apps.example.com/soulbeet",
                obj = payloadWithBaseUrl("https://nav.example.com"),
            ).navidrome,
        )

        // Co-hosted non-proxy path returns null.
        assertNull(
            apiClient.parseNativeAuthExchangeResponse(
                normalizedServerBase = "https://apps.example.com/soulbeet",
                obj = payloadWithBaseUrl("https://apps.example.com/navidrome"),
            ).navidrome,
        )

        // Path traversal or userinfo returns null.
        assertNull(
            apiClient.parseNativeAuthExchangeResponse(
                normalizedServerBase = "https://apps.example.com/soulbeet",
                obj = payloadWithBaseUrl("/api/navidrome-proxy/../navidrome"),
            ).navidrome,
        )
        assertNull(
            apiClient.parseNativeAuthExchangeResponse(
                normalizedServerBase = "https://apps.example.com/soulbeet",
                obj = payloadWithBaseUrl("https://user:pass@apps.example.com/soulbeet/api/navidrome-proxy"),
            ).navidrome,
        )
    }

    @Test
    fun isSoulbeetProxyUrlMatchesRustRules() {
        // Allowed root, subpath, default ports, case-folding, IPv6
        assertTrue(
            isSoulbeetProxyUrl(
                "https://music.example.com/api/navidrome-proxy",
                "https://music.example.com",
            ),
        )
        assertTrue(
            isSoulbeetProxyUrl(
                "https://music.example.com/api/navidrome-proxy/rest/stream?id=1",
                "https://music.example.com/",
            ),
        )
        assertTrue(
            isSoulbeetProxyUrl(
                "http://example.com/api/navidrome-proxy/rest/getArtists",
                "http://example.com:80",
            ),
        )
        assertTrue(
            isSoulbeetProxyUrl(
                "https://example.com:443/soulbeet/api/navidrome-proxy/rest/stream",
                "HTTPS://EXAMPLE.COM/soulbeet/",
            ),
        )
        assertTrue(
            isSoulbeetProxyUrl(
                "https://[0:0:0:0:0:0:0:1]/soulbeet/api/navidrome-proxy/rest/stream",
                "https://[::1]:443/soulbeet",
            ),
        )

        // Rejected: different origin, scheme, port, non-HTTP, userinfo, non-proxy subpath, traversal
        assertFalse(
            isSoulbeetProxyUrl(
                "http://example.com/api/navidrome-proxy",
                "https://example.com",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://other.example.com/api/navidrome-proxy",
                "https://example.com",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "http://example.com:8080/api/navidrome-proxy",
                "http://example.com:80",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "file:///soulbeet/api/navidrome-proxy",
                "file:///soulbeet",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://user@example.com/api/navidrome-proxy",
                "https://example.com",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://user:pass@example.com/api/navidrome-proxy",
                "https://example.com",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://@example.com/api/navidrome-proxy",
                "https://example.com",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://apps.example.com/soulbeet/api/navidrome-proxy-evil/rest/getArtists",
                "https://apps.example.com/soulbeet",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://apps.example.com/soulbeet/api/navidrome-proxy/../navidrome",
                "https://apps.example.com/soulbeet",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://apps.example.com/soulbeet/api/navidrome-proxy/rest/..",
                "https://apps.example.com/soulbeet",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://apps.example.com/soulbeet/api/navidrome-proxy/%2e%2e/navidrome",
                "https://apps.example.com/soulbeet",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://apps.example.com/soulbeet/api/navidrome-proxy/rest%2f..%2fnavidrome",
                "https://apps.example.com/soulbeet",
            ),
        )
        assertFalse(
            isSoulbeetProxyUrl(
                "https://apps.example.com/soulbeet/api/navidrome-proxy/%5c/navidrome",
                "https://apps.example.com/soulbeet",
            ),
        )
    }
}
