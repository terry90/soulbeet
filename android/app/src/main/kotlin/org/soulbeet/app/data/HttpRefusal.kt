package org.soulbeet.app.data

import java.io.IOException
import org.json.JSONObject

/** The server answered, but not with what was asked for. [code] is its own name for the reason. */
internal class HttpRefusal(val status: Int, val code: String?) : IOException("HTTP $status ${code.orEmpty()}".trim()) {
    companion object {
        fun from(status: Int, body: String): HttpRefusal {
            val details = runCatching {
                JSONObject(body).getJSONObject("data").getJSONObject("ServerError").getJSONObject("details")
            }.getOrNull()
            return HttpRefusal(status, details?.optString("code")?.takeIf { it.isNotEmpty() })
        }
    }
}
