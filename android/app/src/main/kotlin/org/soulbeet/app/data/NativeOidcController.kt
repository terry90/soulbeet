package org.soulbeet.app.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import java.io.IOException
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64

data class NativeOidcUiState(
    val probedServerUrl: String = "",
    val ssoProviderName: String? = null,
    val isProbingOptions: Boolean = false,
    /** The server did not say which other ways to sign in it has. */
    val optionsFailed: Boolean = false,
    val isAwaitingBrowser: Boolean = false,
    val isExchanging: Boolean = false,
)

/**
 * Handles native SSO sign-in via Chrome Custom Tabs and `soulbeet://auth/callback`, bouncing
 * cleanly through Soulbeet's existing server callback so self-hosters need zero extra redirect URIs.
 *
 * Persists the ephemeral verifier + state encrypted in [AppPreferencesStore] with a 10-minute TTL
 * so Android activity process death during 2FA/passkey sign-in never breaks callback completion.
 */
class NativeOidcController(
    private val apiClient: SoulbeetApiClient,
    private val savePendingFlow: suspend (PendingOidcFlow) -> Unit,
    private val readPendingFlow: suspend () -> PendingOidcFlow?,
    private val clearPendingFlow: suspend () -> Unit,
    private val nowMs: () -> Long = { System.currentTimeMillis() },
) {
    private val _state = MutableStateFlow(NativeOidcUiState())
    val state: StateFlow<NativeOidcUiState> = _state.asStateFlow()

    /** Asks a server once which ways to sign in it has, and again only when [retry] is asked for. */
    suspend fun probeServerOptions(rawServerUrl: String, retry: Boolean = false) {
        val normalized = runCatching { SoulbeetApiClient.normalizeBaseUrl(rawServerUrl) }.getOrNull()
        if (normalized.isNullOrBlank()) {
            _state.update {
                it.copy(
                    probedServerUrl = "",
                    ssoProviderName = null,
                    isProbingOptions = false,
                    optionsFailed = false,
                )
            }
            return
        }
        val known = _state.value
        if (known.probedServerUrl == normalized && (known.isProbingOptions || !retry)) return
        _state.update {
            it.copy(
                probedServerUrl = normalized,
                ssoProviderName = null,
                isProbingOptions = true,
                // Stays through a retry, so that the row keeps its button.
                optionsFailed = it.optionsFailed && it.probedServerUrl == normalized,
            )
        }
        val result = apiClient.getLoginOptions(normalized)
        val provider = result.getOrNull()?.ssoProvider?.takeIf { it.isNotBlank() }
        _state.update { cur ->
            if (cur.probedServerUrl != normalized) {
                cur
            } else {
                cur.copy(
                    ssoProviderName = provider,
                    isProbingOptions = false,
                    optionsFailed = result.isFailure,
                )
            }
        }
    }

    // Only exchange a callback after reading and removing the saved sign-in.
    private suspend fun <T> pendingSignIn(action: suspend () -> T): Result<T> = try {
        Result.success(action())
    } catch (_: IOException) {
        Result.failure(SignInException(SignInFailure.BrowserStopped))
    } catch (_: ClassCastException) {
        Result.failure(SignInException(SignInFailure.BrowserStopped))
    } catch (_: SecurityException) {
        Result.failure(SignInException(SignInFailure.BrowserStopped))
    }

    /** [open] opens the address in a browser and says whether one came. */
    suspend fun startSignIn(rawServerUrl: String, open: (String) -> Boolean): Result<Unit> {
        val normalized = runCatching { SoulbeetApiClient.normalizeBaseUrl(rawServerUrl) }
            .getOrElse { return Result.failure(SignInException(SignInFailure.Address)) }

        val verifier = generateCodeVerifier()
        val challenge = computeS256Challenge(verifier)
        val clientState = generateClientState()

        val flow = PendingOidcFlow(
            serverUrl = normalized,
            codeVerifier = verifier,
            clientState = clientState,
            createdAtMs = nowMs(),
        )
        pendingSignIn { savePendingFlow(flow) }.onFailure { return Result.failure(it) }

        val loginUrl = buildNativeLoginUrl(
            serverUrl = normalized,
            codeChallenge = challenge,
            clientState = clientState,
        )
        _state.update { it.copy(isAwaitingBrowser = true, isExchanging = false) }
        if (open(loginUrl)) return Result.success(Unit)
        giveUp()
        return Result.failure(SignInException(SignInFailure.BrowserStopped))
    }

    /** Somebody signed in another way, so what the browser may still bring counts no more. */
    suspend fun giveUp() {
        pendingSignIn { clearPendingFlow() }
        _state.update { it.copy(isAwaitingBrowser = false, isExchanging = false) }
    }

    internal suspend fun pendingRecovery(): PendingOidcFlow? = pendingSignIn(readPendingFlow).getOrNull()

    fun onResumedWithoutCallback() {
        if (_state.value.isAwaitingBrowser && !_state.value.isExchanging) {
            _state.update { it.copy(isAwaitingBrowser = false) }
        }
    }

    suspend fun handleCallback(
        code: String?,
        error: String?,
        returnedState: String?,
        deviceName: String,
    ): Result<Pair<String, NativeAuthExchangeResult>> {
        fun stopped(failure: SignInFailure): Result<Pair<String, NativeAuthExchangeResult>> {
            _state.update { it.copy(isAwaitingBrowser = false, isExchanging = false) }
            return Result.failure(SignInException(failure))
        }

        val pending = pendingSignIn {
            val saved = readPendingFlow()
            clearPendingFlow()
            saved
        }.getOrNull()
        if (pending == null || nowMs() - pending.createdAtMs !in 0L..FLOW_TTL_MS) {
            return stopped(SignInFailure.BrowserStopped)
        }
        if (returnedState.isNullOrBlank() || !constantTimeEquals(pending.clientState, returnedState)) {
            return stopped(SignInFailure.BrowserStopped)
        }
        if (!error.isNullOrBlank()) return stopped(SignInFailure.ofSsoCode(error))
        if (code.isNullOrBlank()) return stopped(SignInFailure.BrowserStopped)

        _state.update { it.copy(isAwaitingBrowser = false, isExchanging = true) }
        val result = apiClient.exchangeNativeHandoff(
            baseUrl = pending.serverUrl,
            code = code,
            codeVerifier = pending.codeVerifier,
            deviceName = deviceName,
        )
        _state.update { it.copy(isExchanging = false) }
        return result.map { pending.serverUrl to it }
    }

    companion object {
        const val FLOW_TTL_MS: Long = 10L * 60L * 1000L

        private val secureRandom = SecureRandom()
        private val urlEncoder = Base64.getUrlEncoder().withoutPadding()

        fun generateCodeVerifier(): String {
            val bytes = ByteArray(32)
            secureRandom.nextBytes(bytes)
            return urlEncoder.encodeToString(bytes)
        }

        fun computeS256Challenge(verifier: String): String {
            val digest = MessageDigest.getInstance("SHA-256")
                .digest(verifier.toByteArray(StandardCharsets.US_ASCII))
            return urlEncoder.encodeToString(digest)
        }

        fun generateClientState(): String {
            val bytes = ByteArray(24)
            secureRandom.nextBytes(bytes)
            return urlEncoder.encodeToString(bytes)
        }

        fun buildNativeLoginUrl(
            serverUrl: String,
            codeChallenge: String,
            clientState: String,
        ): String {
            val base = serverUrl.trim().trimEnd('/')
            val encodedRedirect = URLEncoder.encode(
                IncomingIntentRouter.ANDROID_OIDC_REDIRECT_URI,
                StandardCharsets.UTF_8.name(),
            )
            val encodedChallenge = URLEncoder.encode(codeChallenge, StandardCharsets.UTF_8.name())
            val encodedState = URLEncoder.encode(clientState, StandardCharsets.UTF_8.name())
            return "$base/api/auth/oidc/login?native_redirect=$encodedRedirect&code_challenge=$encodedChallenge&client_state=$encodedState"
        }

        fun constantTimeEquals(a: String, b: String): Boolean =
            MessageDigest.isEqual(
                a.toByteArray(StandardCharsets.UTF_8),
                b.toByteArray(StandardCharsets.UTF_8),
            )
    }
}
