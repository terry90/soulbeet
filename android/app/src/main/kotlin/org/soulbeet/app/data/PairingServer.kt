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
        ask("api/auth/pairing/revoke", JSONObject().put("pairing_id", id), revoking = true) {}

    private suspend fun <T> ask(
        path: String,
        body: JSONObject?,
        revoking: Boolean = false,
        read: (String) -> T,
    ): PairingAnswer<T> =
        try {
            val leaving = if (revoking) apiClient.sessions?.departing(config) else null
            val client = if (leaving != null) apiClient.forSignOut() else apiClient
            client.askAs(leaving ?: config, path, body) { status, answer ->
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

        /** How a server that names no reason refuses an account with the password it was given. */
        private const val OLD_PASSWORD_REFUSAL = "still has the default password"

        fun failureOf(status: Int, body: String): PairingFailure {
            val refusal = refusalIn(body)
            return when {
                refusal?.optString("reason") == "choose_password" -> PairingFailure.ChoosePassword
                status == 403 && OLD_PASSWORD_REFUSAL in body -> PairingFailure.ChoosePassword
                status == 401 -> PairingFailure.SignedOut
                status == 404 || status == 409 -> PairingFailure.Gone
                status == 429 -> PairingFailure.TooMany(refusal?.optLong("seconds", USUAL_WAIT_SECS) ?: USUAL_WAIT_SECS)
                else -> PairingFailure.Other
            }
        }

        private fun refusalIn(body: String): JSONObject? = try {
            JSONObject(body).getJSONObject("data").getJSONObject("ServerError").getJSONObject("details")
        } catch (_: JSONException) {
            null
        }
    }
}
