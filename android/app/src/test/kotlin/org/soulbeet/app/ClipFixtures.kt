package org.soulbeet.app

import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.soulbeet.core.FfiCachePolicy
import org.soulbeet.core.FfiClientConfig
import org.soulbeet.core.FfiClipAnswer
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiClipReport
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiSoulbeetAuth
import org.soulbeet.core.SoulbeetCoreHandle
import org.soulbeet.media.ClipOverMusic
import org.soulbeet.media.ClipSound

/**
 * An answer that the core read from a server. Nothing else can make one. [editions] names the album
 * of a preview that is from another one, by its key.
 */
internal fun clipAnswer(
    ready: Collection<String> = emptyList(),
    later: Collection<String> = emptyList(),
    editions: Map<String, String> = emptyMap(),
): FfiClipAnswer {
    val clips = ready.map { key ->
        val edition = editions[key]?.let(JSONObject::quote)
        key to """{"ready":{"address":"https://example.invalid/$key.m4a","seconds":30,"other_edition":$edition}}"""
    } +
        later.map { it to """{"later":{"retry_secs":5}}""" }
    val said = clips.joinToString(",") { (key, state) -> """{"key":${JSONObject.quote(key)},"state":$state}""" }
    return ClipServer.answer("""{"clips":[$said]}""")
}

private object ClipServer {
    private val listener = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))
    @Volatile private var said = ""

    init {
        thread(isDaemon = true) {
            while (true) listener.accept().use { socket ->
                val asked = socket.getInputStream().bufferedReader()
                val head = generateSequence { asked.readLine()?.takeIf(String::isNotEmpty) }.toList()
                val size = head.first { it.startsWith("content-length", ignoreCase = true) }.substringAfter(':').trim().toInt()
                repeat(size) { asked.read() }
                val sent = said.toByteArray()
                val answer = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: ${sent.size}\r\n\r\n".toByteArray()
                socket.getOutputStream().write(answer + sent)
            }
        }
    }

    private val core by lazy {
        val dir = File.createTempFile("clips", "").apply { delete(); mkdirs() }
        Runtime.getRuntime().addShutdownHook(thread(start = false) { dir.deleteRecursively() })
        runBlocking {
            SoulbeetCoreHandle.open(
                FfiClientConfig(
                    "$dir/mirror.db", "$dir/cache", "$dir/covers", "http://127.0.0.1:${listener.localPort}",
                    FfiSoulbeetAuth.SessionCookie("cookie"), null, "phone", "Phone", FfiDevicePlatform.ANDROID, false,
                    FfiCachePolicy(0uL, 0uL, true, 0u, false, false, false, false),
                ),
            )
        }
    }

    @Synchronized
    fun answer(said: String): FfiClipAnswer {
        this.said = said
        return runBlocking { core.findClips(FfiClipAsk(emptyList(), null, null)) }
    }
}

/** The player and the music of a phone, which write down what they are told. */
internal class FakeClipPhone : ClipSound, ClipMusic {
    val told = mutableListOf<String>()
    val addresses = mutableListOf<String>()
    private val reports = mutableMapOf<ULong, (FfiClipReport) -> Boolean>()

    override var isUnderWay = false
    override var clip = ClipOverMusic.NONE

    override fun hold() {
        told += "hold"
        isUnderWay = false
    }

    override fun goOn() {
        told += "go on"
        isUnderWay = true
    }

    override fun start(attempt: ULong, address: String, report: (FfiClipReport) -> Boolean) {
        told += "start $attempt"
        addresses += address
        reports[attempt] = report
    }

    override fun sound(attempt: ULong) {
        told += "sound $attempt"
    }

    override fun stop(attempt: ULong, another: Boolean) {
        told += if (another) "stop $attempt for another" else "stop $attempt"
    }

    /** What the player says of an attempt, and whether it may be heard then. */
    fun says(attempt: Int, vararg said: FfiClipReport): Boolean = said.map { reports.getValue(attempt.toULong())(it) }.last()
}
