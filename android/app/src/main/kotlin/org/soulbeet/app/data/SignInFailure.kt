package org.soulbeet.app.data

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import org.json.JSONObject
import org.soulbeet.app.R
import org.soulbeet.core.FfiException
import java.io.IOException

/**
 * Why a sign-in did not go through, as in `ui/src/components/login/failure.rs`. It holds nothing of
 * the server's text, so none can reach the screen.
 */
sealed class SignInFailure(@StringRes private val text: Int) {
    /** The username or the password is wrong. Which one is never told apart. */
    data object Credentials : SignInFailure(R.string.errors_invalid_credentials)

    /** Too many attempts, with the seconds to wait when the server gave them. */
    data class Wait(val seconds: Int?) : SignInFailure(R.string.auth_wait_a_while)

    /** This server takes sign-ins over HTTPS only. */
    data object NeedsHttps : SignInFailure(R.string.auth_needs_https)

    /** A reason only the server's owner can change. */
    data object Refused : SignInFailure(R.string.auth_refused)

    /** No usable answer: a timeout, a server error or a reply that makes no sense. */
    data object Unavailable : SignInFailure(R.string.auth_unavailable)

    /** Nothing that is Soulbeet answers at the typed address. */
    data object NoAnswer : SignInFailure(R.string.auth_no_answer)

    /** The server address is missing or not an address. */
    data object Address : SignInFailure(R.string.auth_address_needed)

    /** The account still has the default password, to be changed on the web first. */
    data object DefaultPassword : SignInFailure(R.string.setup_default_password_error)
    data object DefaultPasswordToPair : SignInFailure(R.string.setup_default_password_pair_error)

    data object CodeIncomplete : SignInFailure(R.string.auth_code_incomplete)
    data object CodeRefused : SignInFailure(R.string.auth_code_refused)

    /** A scanned code that is no pairing code. */
    data object CodeUnreadable : SignInFailure(R.string.auth_code_unreadable)

    /** The access key or session cookie was turned down. */
    data object Key : SignInFailure(R.string.auth_key_refused)

    data object SsoFailed : SignInFailure(R.string.errors_sso_failed)
    data object SsoDenied : SignInFailure(R.string.auth_sso_denied)

    /** One answer whether or not the name is taken. */
    data object SsoLinkFirst : SignInFailure(R.string.auth_sso_link_first)
    data object SsoDisabled : SignInFailure(R.string.auth_sso_disabled)

    /** The browser came back too late or without a usable answer. */
    data object BrowserStopped : SignInFailure(R.string.auth_browser_stopped)

    /** Whether a server took the sign-in and turned it down. If none did, the address is what to look at. */
    val answered: Boolean get() = this != NoAnswer && this != Address

    /** Whether a server judged what was typed. If none did, a password stays in its field. */
    val turnedDown: Boolean get() = answered && this != Unavailable

    @Composable
    fun message(): String {
        val seconds = (this as? Wait)?.seconds ?: return stringResource(text)
        if (seconds <= 99) {
            val left = seconds.coerceAtLeast(1)
            return pluralStringResource(R.plurals.auth_wait_seconds, left, left)
        }
        val minutes = (seconds - 1) / 60 + 1
        return pluralStringResource(R.plurals.auth_wait_minutes, minutes, minutes)
    }

    companion object {
        /** The failure an HTTP status and the server's error body stand for. */
        fun ofStatus(status: Int, body: String): SignInFailure {
            val details = runCatching {
                JSONObject(body).getJSONObject("data").getJSONObject("ServerError").getJSONObject("details")
            }.getOrNull()
            val reason = details?.optString("reason")
            return when (status) {
                401 -> Credentials
                429 -> Wait(details?.optInt("seconds", -1)?.takeIf { reason == "wait" && it >= 0 })
                409 -> if (reason == "https_required") NeedsHttps else Refused
                403 -> Refused
                // No Soulbeet server lacks these addresses.
                404, 405 -> NoAnswer
                else -> Unavailable
            }
        }

        /** The failure a browser sign-in came back with, by the server's code for it. */
        fun ofSsoCode(code: String): SignInFailure = when (code.trim()) {
            "denied" -> SsoDenied
            // Older servers send a code of its own for a name that is taken.
            "not_registered", "account_exists", "conflict" -> SsoLinkFirst
            "disabled" -> SsoDisabled
            "password_change_required" -> DefaultPassword
            else -> SsoFailed
        }

        /** What [error] says about a sign-in. Its own text goes to nobody. */
        fun of(error: Throwable): SignInFailure = when (error) {
            is SignInException -> error.failure
            is FfiException.ServerHttp -> ofStatus(error.status.toInt(), error.body)
            is FfiException.Http -> NoAnswer
            else -> Unavailable
        }
    }
}

class SignInException(val failure: SignInFailure) : IOException(failure.toString())

/** Where a sign-in starts. What comes of it is told right above its button. */
enum class SignInPlace { BROWSER, PASSWORD, KEY, PAIRING }

/** A failed sign-in. Every [attempt] has its own number, so two alike are still two. */
data class FailedSignIn(val place: SignInPlace, val failure: SignInFailure, val attempt: Int)
