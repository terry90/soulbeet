package org.soulbeet.app

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.failureReason

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class FailureReasonTest {
    /** Why saving a playlist did not work when the server answers with [code] and [answer]. */
    private fun reason(code: Int, answer: String = "{}"): Int = runBlocking {
        val server = AnsweringServer()
        val failed = server.client(code, answer).createPlaylist(server.signedIn, "Evening", songIds = listOf("s1"))
        failureReason(checkNotNull(failed.exceptionOrNull()))
    }

    @Test
    fun theWordsOfTheServerAreNeverShown() {
        val refused = """{"message":"Navidrome refused: code 0","details":{"code":"navidrome_refused"}}"""
        assertEquals(R.string.errors_code_navidrome_refused, reason(409, refused))
        assertEquals(R.string.errors_code_rate_limited, reason(429))
        assertEquals(R.string.errors_session_expired, reason(401))
        assertEquals(R.string.errors_permission_denied, reason(403))
        assertEquals(R.string.errors_try_again, reason(500, "Internal Server Error"))
        assertEquals(R.string.errors_try_again, reason(409, """{"details":{"code":"new_in_a_later_version"}}"""))
        assertEquals(R.string.errors_server_unreachable, reason(0))
        // An answer that cannot be read.
        assertEquals(R.string.errors_try_again, reason(200, "<html>"))
    }
}
