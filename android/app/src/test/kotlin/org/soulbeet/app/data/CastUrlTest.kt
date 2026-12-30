package org.soulbeet.app.data

import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class CastUrlTest {
    private val config = PersistedAppConfig(
        serverUrl = "https://music.example.com:8443/library/", authKind = StoredAuthKind.BEARER, authToken = "session",
    )
    private val requests = mutableListOf<Request>()
    private var ticket = "x".repeat(43)
    private val api = SoulbeetApiClient(OkHttpClient.Builder().addInterceptor { chain ->
        val request = chain.request()
        requests += request
        Response.Builder().request(request).protocol(Protocol.HTTP_1_1).code(200).message("")
            .body(JSONObject().put("ticket", ticket).toString().toResponseBody()).build()
    }.build())

    @Test
    fun onlyTheTicketLeavesThePhoneAndTheServerBasePathIsKept() = runTest {
        val address = api.castUrl(config, "song", false)
        val request = requests.single()
        assertEquals("POST", request.method)
        assertEquals("/library/api/client/cast", request.url.encodedPath)
        assertEquals("Bearer session", request.header("Authorization"))
        val body = JSONObject(Buffer().also { request.body!!.writeTo(it) }.readUtf8())
        assertEquals("song", body.getString("song_id"))
        assertFalse(body.getBoolean("raw"))
        assertTrue(address == config.serverUrl + "api/cast/stream?ticket=" + ticket)
    }

    @Test
    fun refuseOfflineCredentialsInTheAddressAndMalformedTickets() = runTest {
        for (invalid in listOf(
            config.copy(serverUrl = "https://user@music.example.com"),
            config.copy(serverUrl = "https://music.example.com?key=private"),
            config.copy(offlineOnly = true),
        )) {
            assertTrue(runCatching { api.castUrl(invalid, "song", true) }.isFailure)
        }
        assertTrue(requests.isEmpty())
        ticket = "&other=" + ticket
        assertTrue(runCatching { api.castUrl(config, "song", true) }.isFailure)
        assertEquals(1, requests.size)
    }
}
