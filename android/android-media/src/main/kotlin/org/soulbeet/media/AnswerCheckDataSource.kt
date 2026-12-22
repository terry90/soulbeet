package org.soulbeet.media

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.TransferListener

/**
 * Navidrome refuses a song with a small text answer and status 200. Read its reason here, before
 * the player tries to decode it as audio.
 */
@OptIn(UnstableApi::class)
internal class AnswerCheckDataSource(private val upstream: HttpDataSource) : HttpDataSource by upstream {
    override fun open(dataSpec: DataSpec): Long {
        val length = upstream.open(dataSpec)
        val type = responseHeaders.entries
            .firstOrNull { it.key.equals("Content-Type", ignoreCase = true) }
            ?.value?.firstOrNull()?.substringBefore(';')?.trim()?.lowercase()
        if (type !in TEXT_TYPES) return length
        val code = try {
            SUBSONIC_CODE.find(readAnswer())?.groupValues?.get(1)?.toLongOrNull()
        } finally {
            upstream.close()
        }
        val cause = code?.let(PlaybackFailure::fromSubsonicCode) ?: PlaybackFailure.LOAD
        throw StreamPolicyException("The server refused the song", dataSpec, cause)
    }

    private fun readAnswer(): String {
        val bytes = ByteArray(MAX_ANSWER_BYTES)
        var size = 0
        while (size < bytes.size) {
            val count = upstream.read(bytes, size, bytes.size - size)
            if (count == C.RESULT_END_OF_INPUT) break
            size += count
        }
        return String(bytes, 0, size)
    }

    override fun addTransferListener(transferListener: TransferListener) = upstream.addTransferListener(transferListener)
    override fun read(buffer: ByteArray, offset: Int, length: Int): Int = upstream.read(buffer, offset, length)
    override fun getUri(): Uri? = upstream.uri
    override fun getResponseHeaders(): Map<String, List<String>> = upstream.responseHeaders
    override fun close() = upstream.close()

    private companion object {
        const val MAX_ANSWER_BYTES = 16 * 1024
        val TEXT_TYPES = setOf("application/json", "application/xml", "text/xml", "text/plain", "text/html")
        val SUBSONIC_CODE = Regex("""\bcode["']?\s*[:=]\s*["']?(\d+)""")
    }
}
