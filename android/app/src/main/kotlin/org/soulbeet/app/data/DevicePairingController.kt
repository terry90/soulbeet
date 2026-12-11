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
    val isRedeeming: Boolean = false,
    val error: String? = null,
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

    fun openSheet() {
        _state.update {
            it.copy(
                isSheetOpen = true,
                error = null,
                pendingCleartextConfirm = null,
            )
        }
    }

    fun closeSheet() {
        _state.update {
            DevicePairingUiState(isSheetOpen = false)
        }
    }

    fun clearError() {
        _state.update { it.copy(error = null) }
    }

    fun dismissCleartextConfirm() {
        _state.update { it.copy(pendingCleartextConfirm = null) }
    }

    suspend fun handleScannedQrPayload(
        rawQr: String,
        deviceName: String,
        allowCleartext: Boolean = false,
    ): Result<Pair<String, NativeAuthExchangeResult>>? {
        val parsed = parsePairingUri(rawQr)
        if (parsed == null) {
            _state.update {
                it.copy(
                    error = "That QR code is not a Soulbeet pairing code. Open Settings > Account & Apps on your computer and tap Link a Device.",
                )
            }
            return null
        }
        if (!allowCleartext && isCleartextNonPrivateUrl(parsed.serverUrl)) {
            _state.update {
                it.copy(
                    isSheetOpen = true,
                    pendingCleartextConfirm = parsed,
                    error = null,
                )
            }
            return null
        }
        return redeemParsedUri(parsed, deviceName)
    }

    suspend fun confirmCleartextRedemption(
        deviceName: String,
    ): Result<Pair<String, NativeAuthExchangeResult>>? {
        val pending = _state.value.pendingCleartextConfirm ?: return null
        _state.update { it.copy(pendingCleartextConfirm = null) }
        return redeemParsedUri(pending, deviceName)
    }

    private suspend fun redeemParsedUri(
        parsed: ParsedPairingUri,
        deviceName: String,
    ): Result<Pair<String, NativeAuthExchangeResult>> {
        _state.update { it.copy(isRedeeming = true, error = null) }
        val result = apiClient.redeemPairingCode(
            baseUrl = parsed.serverUrl,
            token = parsed.token,
            manualCode = null,
            deviceName = deviceName,
        )
        return result.fold(
            onSuccess = { exchange ->
                _state.value = DevicePairingUiState(isSheetOpen = false)
                Result.success(parsed.serverUrl to exchange)
            },
            onFailure = { err ->
                _state.update {
                    it.copy(
                        isRedeeming = false,
                        error = err.localizedMessage ?: "This pairing code is invalid or expired. Generate a fresh code and try again.",
                    )
                }
                Result.failure(err)
            },
        )
    }

    suspend fun redeemManualCode(
        serverUrl: String,
        rawCode: String,
        deviceName: String,
    ): Result<Pair<String, NativeAuthExchangeResult>> {
        val normalizedUrl = runCatching { SoulbeetApiClient.normalizeBaseUrl(serverUrl) }
            .getOrElse { err ->
                _state.update { it.copy(error = err.localizedMessage ?: "Enter a valid server address.") }
                return Result.failure(err)
            }
        val normalizedCode = normalizeManualCode(rawCode)
        if (normalizedCode == null) {
            val msg = "Enter the 8-character pairing code shown on your computer (for example K7P4-M9X2)."
            _state.update { it.copy(error = msg) }
            return Result.failure(IllegalArgumentException(msg))
        }
        _state.update { it.copy(isRedeeming = true, error = null) }
        val result = apiClient.redeemPairingCode(
            baseUrl = normalizedUrl,
            token = null,
            manualCode = formatManualCode(normalizedCode),
            deviceName = deviceName,
        )
        return result.fold(
            onSuccess = { exchange ->
                _state.value = DevicePairingUiState(isSheetOpen = false)
                Result.success(normalizedUrl to exchange)
            },
            onFailure = { err ->
                _state.update {
                    it.copy(
                        isRedeeming = false,
                        error = err.localizedMessage ?: "Could not pair with that code. Check the code or generate a new one.",
                    )
                }
                Result.failure(err)
            },
        )
    }

    companion object {
        private const val CROCKFORD_ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
        private const val MANUAL_CODE_LEN = 8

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
