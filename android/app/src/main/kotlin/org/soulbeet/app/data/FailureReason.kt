package org.soulbeet.app.data

import androidx.annotation.StringRes
import java.io.IOException
import org.json.JSONObject
import org.soulbeet.app.R

/** The server answered, but did not do it. [code] is its name for the failure. */
internal class RefusedException(val status: Int, val code: String?) : IOException("HTTP $status $code") {
    companion object {
        fun of(status: Int, body: String) =
            RefusedException(status, runCatching { refusalCode(JSONObject(body)) }.getOrNull())
    }
}

/** The name a server function gives its refusal, from the [answer] it sent. */
internal fun refusalCode(answer: JSONObject): String? =
    answer.optJSONObject("data")?.optJSONObject("ServerError")?.optJSONObject("details")?.optString("code")

/** Why it did not work. Never the words of the server or the system, which are English and technical. */
@StringRes
internal fun failureReason(error: Throwable): Int = when (error) {
    is RefusedException -> when (error.code) {
        "navidrome_unreachable" -> R.string.errors_code_navidrome_unreachable
        "navidrome_auth_failed" -> R.string.errors_code_navidrome_auth_failed
        "navidrome_not_linked" -> R.string.errors_code_navidrome_not_linked
        "navidrome_circuit_open" -> R.string.errors_code_navidrome_circuit_open
        "navidrome_refused" -> R.string.errors_code_navidrome_refused
        "rate_limited" -> R.string.errors_code_rate_limited
        else -> when (error.status) {
            401 -> R.string.errors_session_expired
            403 -> R.string.errors_permission_denied
            429 -> R.string.errors_code_rate_limited
            else -> R.string.errors_try_again
        }
    }
    is IOException -> R.string.errors_server_unreachable
    else -> R.string.errors_try_again
}
