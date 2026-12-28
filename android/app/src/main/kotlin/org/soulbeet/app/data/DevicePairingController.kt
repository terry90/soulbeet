package org.soulbeet.app.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import org.soulbeet.app.ui.screens.isCleartextNonPrivateUrl
import java.net.URLDecoder
import java.nio.charset.StandardCharsets

data class ParsedPairingUri(
    val serverUrl: String,
    val token: String,
)

data class DevicePairingUiState(
    val isSheetOpen: Boolean = false,
    /** From the code until its session is set up. */
    val isRedeeming: Boolean = false,
    val failure: SignInFailure? = null,
    /** The code went through, so it is used up whatever becomes of its session. */
    val codeSpent: Boolean = false,
    val pendingCleartextConfirm: ParsedPairingUri? = null,
)

/**
 * Pure parser and state controller for 3-second QR device pairing and 8-character Crockford Base32
 * manual code redemption against `POST /api/auth/pairing/redeem`.
 */
class DevicePairingController(
    private val apiClient: SoulbeetApiClient,
) {
    private val _state = MutableStateFlow(DevicePairingUiState())
    val state: StateFlow<DevicePairingUiState> = _state.asStateFlow()

    /** The code sent last, and the one the sheet tells about: none once it was closed. */
    private var latest = 0
    private var shown = 0

    fun openSheet() {
        shown = 0
        _state.value = DevicePairingUiState(isSheetOpen = true)
    }

    fun closeSheet() {
        shown = 0
        _state.value = DevicePairingUiState()
    }

    fun dismissCleartextConfirm() {
        _state.update { it.copy(pendingCleartextConfirm = null) }
    }

    /** What the failure was about has been changed. */
    fun forgetFailure() {
        _state.update { it.copy(failure = null, codeSpent = false) }
    }

    /** Another sign-in is running, so this one ends here. A code that was not sent yet still works. */
    fun refuseWhileBusy() {
        _state.update {
            it.copy(
                isRedeeming = false,
                failure = SignInFailure.Unavailable,
                pendingCleartextConfirm = null,
            )
        }
    }

    /** The code went through, but its session could not be set up. */
    fun sessionFailed(failure: SignInFailure) {
        _state.update { it.copy(isRedeeming = false, failure = failure) }
    }

    suspend fun handleScannedQrPayload(
        rawQr: String,
        deviceName: String,
        allowCleartext: Boolean = false,
        expectedServer: String? = null,
    ): Result<Pair<String, NativeAuthExchangeResult>>? {
        if (_state.value.isRedeeming) return null
        val parsed = parsePairingUri(rawQr)
        if (parsed == null) {
            _state.update { it.copy(failure = SignInFailure.CodeUnreadable) }
            return null
        }
        if (expectedServer != null && parsed.serverUrl != expectedServer) {
            return turnedDown(SignInFailure.CodeRefused)
        }
        if (!allowCleartext && isCleartextNonPrivateUrl(parsed.serverUrl)) {
            _state.update {
                it.copy(
                    isSheetOpen = true,
                    pendingCleartextConfirm = parsed,
                    failure = null,
                )
            }
            return null
        }
        return redeem(parsed.serverUrl, token = parsed.token, deviceName = deviceName)
    }

    suspend fun confirmCleartextRedemption(
        deviceName: String,
    ): Result<Pair<String, NativeAuthExchangeResult>>? {
        val pending = _state.value.pendingCleartextConfirm ?: return null
        _state.update { it.copy(pendingCleartextConfirm = null) }
        return redeem(pending.serverUrl, token = pending.token, deviceName = deviceName)
    }

    suspend fun redeemManualCode(
        serverUrl: String,
        rawCode: String,
        deviceName: String,
    ): Result<Pair<String, NativeAuthExchangeResult>> {
        if (_state.value.isRedeeming) return Result.failure(SignInException(SignInFailure.Unavailable))
        val normalizedUrl = runCatching { SoulbeetApiClient.normalizeBaseUrl(serverUrl) }
            .getOrElse { return turnedDown(SignInFailure.Address) }
        val normalizedCode = normalizeManualCode(rawCode)
            ?: return turnedDown(SignInFailure.CodeIncomplete)
        return redeem(normalizedUrl, manualCode = formatManualCode(normalizedCode), deviceName = deviceName)
    }

    private fun <T> turnedDown(failure: SignInFailure): Result<T> {
        _state.update { it.copy(isRedeeming = false, failure = failure, codeSpent = false) }
        return Result.failure(SignInException(failure))
    }

    private suspend fun redeem(
        serverUrl: String,
        token: String? = null,
        manualCode: String? = null,
        deviceName: String,
    ): Result<Pair<String, NativeAuthExchangeResult>> {
        val mine = ++latest
        shown = mine
        _state.update { it.copy(isRedeeming = true, failure = null, codeSpent = false) }
        return apiClient.redeemPairingCode(
            baseUrl = serverUrl,
            token = token,
            manualCode = manualCode,
            deviceName = deviceName,
        ).fold(
            // Another code was sent meanwhile, so that one decides.
            onSuccess = {
                if (mine == shown) _state.update { it.copy(codeSpent = true) }
                if (mine == latest) {
                    Result.success(serverUrl to it)
                } else {
                    Result.failure(SignInException(SignInFailure.Unavailable))
                }
            },
            onFailure = {
                val failure = SignInFailure.of(it)
                if (mine == shown) turnedDown(failure) else Result.failure(SignInException(failure))
            },
        )
    }

    companion object {
        internal const val CROCKFORD_ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
        internal const val MANUAL_CODE_LEN = 8

        /**
         * Normalizes a human-typed Crockford Base32 pairing code by stripping spaces and hyphens,
         * uppercasing, and mapping lookalikes (`O` -> `0`, `I`/`L` -> `1`).
         * Returns `null` if the result is not exactly 8 valid Crockford characters.
         */
        fun normalizeManualCode(raw: String): String? {
            val sb = StringBuilder(MANUAL_CODE_LEN)
            for (ch in raw) {
                if (ch.isWhitespace() || ch == '-') continue
                if (ch.code > 127) return null
                val upper = when (ch.uppercaseChar()) {
                    'O' -> '0'
                    'I', 'L' -> '1'
                    else -> ch.uppercaseChar()
                }
                if (upper !in CROCKFORD_ALPHABET) return null
                sb.append(upper)
                if (sb.length > MANUAL_CODE_LEN) return null
            }
            return if (sb.length == MANUAL_CODE_LEN) sb.toString() else null
        }

        fun formatManualCode(normalized: String): String =
            if (normalized.length == MANUAL_CODE_LEN) {
                "${normalized.substring(0, 4)}-${normalized.substring(4)}"
            } else {
                normalized
            }

        /**
         * Parses `soulbeet://pair?v=1&s=<url_encoded_server_url>&t=<token>` matching
         * `lib/shared/src/handoff.rs::parse_pairing_uri`.
         */
        fun parsePairingUri(raw: String): ParsedPairingUri? {
            val trimmed = raw.trim()
            if (!trimmed.startsWith("soulbeet://pair?")) return null
            val query = trimmed.removePrefix("soulbeet://pair?")
            var version: String? = null
            var serverUrl: String? = null
            var token: String? = null

            for (part in query.split('&')) {
                val eq = part.indexOf('=')
                if (eq <= 0) return null
                val key = part.substring(0, eq)
                val rawValue = part.substring(eq + 1)
                val decoded = runCatching {
                    // Preserve '+' literally in percent-decoding (RFC 3986 query value)
                    URLDecoder.decode(rawValue.replace("+", "%2B"), StandardCharsets.UTF_8.name())
                }.getOrNull() ?: return null
                when (key) {
                    "v" -> version = decoded
                    "s" -> serverUrl = decoded
                    "t" -> token = decoded
                }
            }

            if (version != "1") return null
            val cleanUrl = serverUrl
                ?.trim()
                ?.trimEnd('/')
                ?.takeIf {
                    it.startsWith("http://", ignoreCase = true) ||
                        it.startsWith("https://", ignoreCase = true)
                }
                ?: return null
            val cleanToken = token?.takeIf { t ->
                t.length in 32..128 && t.all { c ->
                    c in 'a'..'z' || c in 'A'..'Z' || c in '0'..'9' || c == '-' || c == '_'
                }
            } ?: return null

            return ParsedPairingUri(serverUrl = cleanUrl, token = cleanToken)
        }
    }
}
