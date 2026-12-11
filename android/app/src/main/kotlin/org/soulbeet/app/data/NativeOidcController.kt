package org.soulbeet.app.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64

data class NativeOidcUiState(
    val probedServerUrl: String = "",
    val ssoProviderName: String? = null,
    val isProbingOptions: Boolean = false,
    val isAwaitingBrowser: Boolean = false,
    val isExchanging: Boolean = false,
    val error: String? = null,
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

    suspend fun probeServerOptions(rawServerUrl: String) {
        val normalized = runCatching { SoulbeetApiClient.normalizeBaseUrl(rawServerUrl) }.getOrNull()
        if (normalized.isNullOrBlank()) {
            _state.update {
                it.copy(
                    probedServerUrl = "",
                    ssoProviderName = null,
                    isProbingOptions = false,
                )
            }
            return
        }
        if (_state.value.probedServerUrl == normalized && !_state.value.isProbingOptions) {
            return
        }
        _state.update {
            it.copy(
                probedServerUrl = normalized,
                isProbingOptions = true,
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
                )
            }
        }
    }

    suspend fun startSignIn(
        rawServerUrl: String,
    ): Result<String> {
        val normalized = runCatching { SoulbeetApiClient.normalizeBaseUrl(rawServerUrl) }
            .getOrElse { err ->
                _state.update { it.copy(error = err.localizedMessage ?: "Enter your Soulbeet server address first.") }
                return Result.failure(err)
            }

        val verifier = generateCodeVerifier()
        val challenge = computeS256Challenge(verifier)
        val clientState = generateClientState()

        savePendingFlow(
            PendingOidcFlow(
                serverUrl = normalized,
                codeVerifier = verifier,
                clientState = clientState,
                createdAtMs = nowMs(),
            ),
        )

        val loginUrl = buildNativeLoginUrl(
            serverUrl = normalized,
            codeChallenge = challenge,
            clientState = clientState,
        )
        _state.update {
            it.copy(
                isAwaitingBrowser = true,
                isExchanging = false,
                error = null,
            )
        }
        return Result.success(loginUrl)
    }

    fun onResumedWithoutCallback() {
        if (_state.value.isAwaitingBrowser && !_state.value.isExchanging) {
            _state.update { it.copy(isAwaitingBrowser = false) }
        }
    }

    fun clearError() {
        _state.update { it.copy(error = null) }
    }

    suspend fun handleCallback(
        code: String?,
        error: String?,
        returnedState: String?,
        deviceName: String,
    ): Result<Pair<String, NativeAuthExchangeResult>> {
        val pending = readPendingFlow()
        clearPendingFlow()

        if (pending == null) {
            val msg = "That sign-in session is no longer active. Tap Sign in with Browser to try again."
            _state.update { it.copy(isAwaitingBrowser = false, isExchanging = false, error = msg) }
            return Result.failure(IllegalStateException(msg))
        }

        val ageMs = nowMs() - pending.createdAtMs
        if (ageMs < 0L || ageMs > FLOW_TTL_MS) {
            val msg = "Sign-in took too long and expired. Try signing in again."
            _state.update { it.copy(isAwaitingBrowser = false, isExchanging = false, error = msg) }
            return Result.failure(IllegalStateException(msg))
        }

        if (returnedState.isNullOrBlank() || !constantTimeEquals(pending.clientState, returnedState)) {
            val msg = "Sign-in could not be verified. Please start sign-in again from the app."
            _state.update { it.copy(isAwaitingBrowser = false, isExchanging = false, error = msg) }
            return Result.failure(SecurityException(msg))
        }

        if (!error.isNullOrBlank()) {
            val friendly = friendlySsoErrorMessage(error)
            _state.update { it.copy(isAwaitingBrowser = false, isExchanging = false, error = friendly) }
            return Result.failure(IllegalStateException(friendly))
        }

        if (code.isNullOrBlank()) {
            val msg = "Sign-in did not return a completion code. Try again."
            _state.update { it.copy(isAwaitingBrowser = false, isExchanging = false, error = msg) }
            return Result.failure(IllegalStateException(msg))
        }

        _state.update { it.copy(isAwaitingBrowser = false, isExchanging = true, error = null) }
        val result = apiClient.exchangeNativeHandoff(
            baseUrl = pending.serverUrl,
            code = code,
            codeVerifier = pending.codeVerifier,
            deviceName = deviceName,
        )
        return result.fold(
            onSuccess = { exchange ->
                _state.update { it.copy(isAwaitingBrowser = false, isExchanging = false, error = null) }
                Result.success(pending.serverUrl to exchange)
            },
            onFailure = { err ->
                _state.update {
                    it.copy(
                        isAwaitingBrowser = false,
                        isExchanging = false,
                        error = err.localizedMessage ?: "Could not finish sign-in. Please try again.",
                    )
                }
                Result.failure(err)
            },
        )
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

        fun friendlySsoErrorMessage(errorCode: String): String = when (errorCode.trim().lowercase()) {
            "denied", "access_denied" -> "Sign-in was canceled before completion."
            "not_registered" -> "Your account is not set up on this Soulbeet server yet. Ask the server owner to add you."
            "account_exists" -> "An account with that email already exists. Sign in with password once and link browser sign-in in web Settings."
            "disabled" -> "Browser sign-in is not enabled on this server."
            "expired" -> "That sign-in attempt expired. Please try again."
            "password_change_required" -> "Sign in on the web first to replace the temporary password."
            else -> "Browser sign-in could not complete. Please try again."
        }
    }
}
