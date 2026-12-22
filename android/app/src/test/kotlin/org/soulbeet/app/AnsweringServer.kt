package org.soulbeet.app

import java.io.IOException
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind

/** Answers every request alike and keeps the path and body of each. */
internal class AnsweringServer {
    val sent = mutableListOf<Pair<String, String>>()
    val signedIn = PersistedAppConfig(
        serverUrl = "https://soulbeet.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "token",
        username = "anna",
    )

    /** With [code] 0 it cannot be reached. */
    fun client(code: Int, answer: String = "{}", wait: () -> Unit = {}) = SoulbeetApiClient(
        OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            sent += request.url.encodedPath to Buffer().also { request.body?.writeTo(it) }.readUtf8()
            wait()
            if (code == 0) throw IOException("unreachable")
            Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(code)
                .message("X")
                .body(answer.toResponseBody("application/json".toMediaType()))
                .build()
        }.build(),
    )
}
