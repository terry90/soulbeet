package org.soulbeet.app.data

import android.net.Uri
import org.json.JSONException
import org.json.JSONObject
import java.io.IOException

/** How a sheet asks about codes. The server checks the session of every request. */
interface PairingServer {
    suspend fun create(): PairingAnswer<PairingCode>
    suspend fun status(id: String): PairingAnswer<PairingStatus>
    suspend fun revoke(id: String): PairingAnswer<Unit>
}

internal class AccountPairingServer(
    private val apiClient: SoulbeetApiClient,
    private val config: PersistedAppConfig,
) : PairingServer {
    override suspend fun create() = ask("api/auth/pairing/create", JSONObject()) { body ->
        val code = JSONObject(body)
        PairingCode(
            id = code.getString("pairing_id"),
            serverUrl = code.getString("server_url"),
            qrUri = code.getString("qr_uri"),
            manualCode = code.getString("manual_code"),
            lastsSecs = code.getLong("ttl_secs"),
            isOpenHttp = code.getBoolean("is_cleartext_public_http"),
        )
    }

    override suspend fun status(id: String) =
        ask("api/auth/pairing/status?id=${Uri.encode(id)}", null) { body ->
            val status = JSONObject(body)
            PairingStatus(
                state = when (val state = status.getString("state")) {
                    "pending" -> PairingState.PENDING
                    "redeemed" -> PairingState.REDEEMED
                    "expired" -> PairingState.EXPIRED
                    "revoked" -> PairingState.REVOKED
                    else -> throw JSONException("unknown state $state")
                },
                deviceName = if (status.isNull("redeemed_device_name")) null else status.getString("redeemed_device_name"),
                expiresInSecs = if (status.isNull("expires_in_secs")) null else status.getLong("expires_in_secs"),
            )
        }

    override suspend fun revoke(id: String) =
        ask("api/auth/pairing/revoke", JSONObject().put("pairing_id", id)) {}

    private suspend fun <T> ask(path: String, body: JSONObject?, read: (String) -> T): PairingAnswer<T> =
        try {
            apiClient.askAs(config, path, body) { status, answer ->
                if (status in 200..299) {
                    PairingAnswer.Told(read(answer))
                } else {
                    PairingAnswer.Refused(failureOf(status, answer))
                }
            }
        } catch (_: IOException) {
            PairingAnswer.Refused(PairingFailure.Unreachable)
        } catch (_: JSONException) {
            PairingAnswer.Refused(PairingFailure.Other)
        }

    internal companion object {
        /** The window in which the server counts codes, for one that names no time. */
        private const val USUAL_WAIT_SECS = 60L

        fun failureOf(status: Int, body: String): PairingFailure = when (status) {
            401 -> PairingFailure.SignedOut
            403 -> PairingFailure.ChoosePassword
            404, 409 -> PairingFailure.Gone
            429 -> PairingFailure.TooMany(waitOf(body) ?: USUAL_WAIT_SECS)
            else -> PairingFailure.Other
        }

        private fun waitOf(body: String): Long? = try {
            JSONObject(body).getJSONObject("data").getJSONObject("ServerError")
                .getJSONObject("details").getLong("seconds")
        } catch (_: JSONException) {
            null
        }
    }
}
