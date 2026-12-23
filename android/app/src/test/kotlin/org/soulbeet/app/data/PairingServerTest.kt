package org.soulbeet.app.data

import java.io.File
import java.io.IOException
import kotlinx.coroutines.test.runTest
import okhttp3.Interceptor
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
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.ui.screens.isCleartextNonPrivateUrl
import org.soulbeet.core.isLoopbackAddress

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PairingServerTest {
    private val asked = mutableListOf<Request>()

    private fun server(answer: () -> Pair<Int, String>): PairingServer {
        val client = OkHttpClient.Builder().addInterceptor(
            Interceptor { chain ->
                asked += chain.request()
                val (status, body) = answer()
                Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(status).message("")
                    .body(body.toResponseBody("application/json".toMediaType())).build()
            },
        ).build()
        val config = PersistedAppConfig(
            serverUrl = "https://music.example.com/", authKind = StoredAuthKind.BEARER, authToken = "session",
        )
        return AccountPairingServer(SoulbeetApiClient(client), config)
    }

    private fun <T> PairingAnswer<T>.told(): T = (this as PairingAnswer.Told).value

    private fun Request.text(): String = Buffer().also { body?.writeTo(it) }.readUtf8()

    @Test
    fun aCodeIsMadeFollowedAndGivenBackWithTheSessionOfThisDevice() = runTest {
        val code = server {
            200 to """{"pairing_id":"a/b","server_url":"https://music.example.com","qr_uri":"soulbeet://pair?v=1",
                "qr_svg":"","manual_code":"0000-0000","expires_at":90,"ttl_secs":90,"is_cleartext_public_http":true}"""
        }.create().told()
        assertEquals("a/b", code.id)
        assertEquals(90L, code.lastsSecs)
        assertTrue(code.isOpenHttp)

        val pending = server { 200 to """{"state":"pending","expires_in_secs":41}""" }.status(code.id).told()
        assertEquals(PairingStatus(PairingState.PENDING, null, 41), pending)
        val linked = server { 200 to """{"state":"redeemed","redeemed_device_name":"Pixel 8"}""" }.status(code.id).told()
        assertEquals(PairingStatus(PairingState.REDEEMED, "Pixel 8", null), linked)
        server { 200 to "null" }.revoke(code.id).told()

        assertEquals(
            listOf(
                "POST /api/auth/pairing/create", "GET /api/auth/pairing/status?id=a%2Fb",
                "GET /api/auth/pairing/status?id=a%2Fb", "POST /api/auth/pairing/revoke",
            ),
            asked.map { "${it.method} ${it.url.toString().removePrefix("https://music.example.com")}" },
        )
        assertTrue(asked.all { it.header("Authorization") == "Bearer session" })
        assertEquals("a/b", JSONObject(asked.last().text()).getString("pairing_id"))
    }

    @Test
    fun aRefusalBecomesAReasonAndNeverTheServersText() = runTest {
        val wait = """{"message":"Too many","data":{"ServerError":{"message":"Too many","code":429,
            "details":{"reason":"wait","seconds":42}}}}"""
        val choose = """{"message":"No","data":{"ServerError":{"message":"No","code":403,
            "details":{"reason":"choose_password"}}}}"""
        val cases = mapOf(
            (429 to wait) to PairingFailure.TooMany(42),
            (429 to "slow down") to PairingFailure.TooMany(60),
            (403 to choose) to PairingFailure.ChoosePassword,
            (403 to "The account alice still has the default password. Choose your own.") to PairingFailure.ChoosePassword,
            (403 to "Not allowed") to PairingFailure.Other,
            (401 to "") to PairingFailure.SignedOut,
            (409 to "{}") to PairingFailure.Gone,
            (502 to "<html>") to PairingFailure.Other,
            (200 to "<html>") to PairingFailure.Other,
        )
        for ((answer, reason) in cases) {
            val refused = server { answer }.create() as PairingAnswer.Refused
            assertEquals("$answer", reason, refused.failure)
        }
        val silent = server { throw IOException("music.example.com: no route") }.create() as PairingAnswer.Refused
        assertEquals(PairingFailure.Unreachable, silent.failure)
    }

    /** The server and the clients in Rust read the same list. */
    @Test
    fun everyClientWarnsAboutTheSameAddresses() {
        val groups = JSONObject(File("../../lib/shared/tests/server_addresses.json").readText())
        for (group in listOf("protected", "this_computer", "open")) {
            val addresses = groups.getJSONArray(group)
            assertTrue(group, addresses.length() > 0)
            for (address in List(addresses.length(), addresses::getString)) {
                assertEquals(address, group == "open", isCleartextNonPrivateUrl(" $address "))
                assertEquals(address, group == "this_computer", isLoopbackAddress(address))
            }
        }
        for (typing in listOf("", "h", "http:/", "http://", "music.example.com")) {
            assertFalse(typing, isCleartextNonPrivateUrl(typing))
        }
    }
}
