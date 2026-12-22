package org.soulbeet.app.data

import kotlinx.coroutines.test.runTest
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiException
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.time.Duration.Companion.milliseconds

private const val SERVER = "https://music.example.com"
private const val SERVER_TEXT = "no account named mara on music.example.com"

/** An error body as Soulbeet sends it. */
private fun refusal(status: Int, details: String? = null): String {
    val more = details?.let { ""","details":$it""" }.orEmpty()
    return """{"message":"error running server function: $SERVER_TEXT","code":$status,"data":{"ServerError":{"message":"$SERVER_TEXT","code":$status$more}}}"""
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SignInFailureTest {
    private fun answering(status: Int, body: String, cookie: String? = null) = SoulbeetApiClient(
        OkHttpClient.Builder().addInterceptor(
            Interceptor { chain ->
                Response.Builder()
                    .request(chain.request())
                    .protocol(Protocol.HTTP_1_1)
                    .code(status)
                    .message("x")
                    .apply { if (cookie != null) header("Set-Cookie", cookie) }
                    .body(body.toResponseBody("application/json".toMediaType()))
                    .build()
            },
        ).build(),
    )

    private suspend fun signIn(client: SoulbeetApiClient, server: String = SERVER) =
        client.login(server, "mara", "not the one").exceptionOrNull()

    @Test
    fun aRefusedPasswordIsToldFromEveryOtherFailure() = runTest {
        for ((status, body, failure) in listOf(
            Triple(401, refusal(401), SignInFailure.Credentials),
            Triple(401, "", SignInFailure.Credentials),
            Triple(429, refusal(429, """{"reason":"wait","seconds":30}"""), SignInFailure.Wait(30)),
            Triple(429, "slow down", SignInFailure.Wait(null)),
            Triple(409, refusal(409, """{"reason":"https_required"}"""), SignInFailure.NeedsHttps),
            Triple(409, refusal(409), SignInFailure.Refused),
            Triple(403, "<html>", SignInFailure.Refused),
            Triple(404, "<html>", SignInFailure.NoAnswer),
            Triple(500, refusal(500), SignInFailure.Unavailable),
            Triple(503, "<html>503 Service Temporarily Unavailable</html>", SignInFailure.Unavailable),
            // Something else answers there: no session comes back.
            Triple(200, "<html>", SignInFailure.Unavailable),
            Triple(200, "{}", SignInFailure.Unavailable),
            Triple(200, """{"password_change_required":true}""", SignInFailure.DefaultPassword),
        )) {
            val error = signIn(answering(status, body))
            assertEquals("$status $body", failure, (error as SignInException).failure)
            assertFalse("$error", error.toString().contains("mara"))
            assertNull(error.cause)
        }
        assertEquals(
            "mara",
            answering(200, """{"username":"mara"}""", "auth_token=t; HttpOnly").login(SERVER, "mara", "pw").getOrThrow().username,
        )
    }

    @Test
    fun aServerThatNeverAnswersIsToldFromOneThatHangsUp() = runTest {
        val client = SoulbeetApiClient(
            OkHttpClient.Builder().readTimeout(300, TimeUnit.MILLISECONDS).retryOnConnectionFailure(false).build(),
        )
        val socket = ServerSocket(0, 5, InetAddress.getLoopbackAddress())
        val address = "http://127.0.0.1:${socket.localPort}"
        suspend fun failure() = (signIn(client, address) as SignInException).failure
        assertEquals("silent", SignInFailure.NoAnswer, failure())
        socket.accept().close()
        val hangUp = thread { socket.accept().close() }
        assertEquals("hung up", SignInFailure.Unavailable, failure())
        hangUp.join()
        socket.close()
        assertEquals("nobody", SignInFailure.NoAnswer, failure())
        for (missing in listOf("", "  ", "https://", "music example")) {
            assertEquals(missing, SignInFailure.Address, (signIn(client, missing) as SignInException).failure)
        }
    }

    @Test
    fun aSignInEndsAtItsLimitAndTheLateAnswerIsNotTaken() = runTest {
        val body = """{"username":"mara"}"""
        val answer = "HTTP/1.1 200 OK\r\nSet-Cookie: auth_token=late\r\nContent-Length: ${body.length}\r\n\r\n$body"
        ServerSocket(0, 5, InetAddress.getLoopbackAddress()).use { socket ->
            // Never silent for long, so no pause between two bytes ends it.
            val slow = thread {
                socket.accept().use { listener ->
                    runCatching {
                        for (byte in answer.toByteArray()) {
                            listener.getOutputStream().write(byte.toInt())
                            Thread.sleep(20)
                        }
                    }
                }
            }
            val client = SoulbeetApiClient(OkHttpClient(), signInLimit = 500.milliseconds)
            val outcome = client.login("http://127.0.0.1:${socket.localPort}", "mara", "pw")
            assertEquals(SignInFailure.NoAnswer, (outcome.exceptionOrNull() as? SignInException)?.failure)
            slow.join()
        }
    }

    @Test
    fun aRefusedCodeNeverBlamesAPassword() = runTest {
        for ((status, body, pairing, browser) in listOf(
            listOf(409, refusal(409), SignInFailure.CodeRefused, SignInFailure.BrowserStopped),
            listOf(403, refusal(403), SignInFailure.DefaultPasswordToPair, SignInFailure.DefaultPassword),
            listOf(200, """{"password_change_required":true}""", SignInFailure.DefaultPasswordToPair, SignInFailure.DefaultPassword),
            listOf(429, refusal(429, """{"reason":"wait","seconds":4}"""), SignInFailure.Wait(4), SignInFailure.Wait(4)),
            listOf(401, refusal(401), SignInFailure.Unavailable, SignInFailure.Unavailable),
            listOf(200, "{}", SignInFailure.Unavailable, SignInFailure.Unavailable),
        )) {
            val client = answering(status as Int, body as String)
            val paired = client.redeemPairingCode(SERVER, manualCode = "K7P4-M9X2").exceptionOrNull()
            assertEquals("$status $body", pairing, (paired as SignInException).failure)
            val exchanged = client.exchangeNativeHandoff(SERVER, "code", "verifier").exceptionOrNull()
            assertEquals("$status $body", browser, (exchanged as SignInException).failure)
        }
    }

    @Test
    fun theCoreSaysWhyAKeyWasTurnedDown() {
        for ((error, failure) in listOf(
            FfiException.ServerHttp(401u, SERVER_TEXT) to SignInFailure.Credentials,
            FfiException.ServerHttp(503u, "<html>") to SignInFailure.Unavailable,
            FfiException.Http("connection refused: $SERVER") to SignInFailure.NoAnswer,
            FfiException.Database(SERVER_TEXT) to SignInFailure.Unavailable,
            IllegalStateException(SERVER_TEXT) to SignInFailure.Unavailable,
        )) {
            assertEquals("$error", failure, SignInFailure.of(error))
        }
    }

    @Test
    fun aBrowserSignInNeverSaysWhetherAnAccountExists() {
        for (code in listOf("not_registered", "account_exists", "conflict")) {
            assertEquals(code, SignInFailure.SsoLinkFirst, SignInFailure.ofSsoCode(code))
        }
        assertEquals(SignInFailure.SsoDenied, SignInFailure.ofSsoCode("denied"))
        assertEquals(SignInFailure.DefaultPassword, SignInFailure.ofSsoCode("password_change_required"))
        assertEquals(SignInFailure.SsoFailed, SignInFailure.ofSsoCode("<b>$SERVER_TEXT</b>"))
    }
}
