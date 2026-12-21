package org.soulbeet.media

import okhttp3.Request
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import org.conscrypt.Conscrypt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import java.net.InetAddress
import java.net.Proxy
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.SSLSocket
import kotlin.concurrent.thread

class SoulbeetHttpTest {
    private val identity = HeldCertificate.Builder().addSubjectAlternativeName("127.0.0.1").build()
    private val server = SSLContext.getInstance("TLS", Conscrypt.newProvider()).apply {
        val keys = HandshakeCertificates.Builder().heldCertificate(identity).build()
        init(arrayOf(keys.keyManager), null, null)
    }
    private val trusted = SoulbeetHttp(
        HandshakeCertificates.Builder().addTrustedCertificate(identity.certificate).build().trustManager,
    )

    @Test
    fun connectsToHybridAndClassicalServers() {
        checkConnection("TLSv1.3", "X25519MLKEM768", trusted)
        checkConnection("TLSv1.3", "X25519", trusted)
        checkConnection("TLSv1.2", "P-256", trusted)
    }

    @Test
    fun rejectsUntrustedHybridServer() {
        assertThrows(SSLHandshakeException::class.java) {
            checkConnection("TLSv1.3", "X25519MLKEM768", SoulbeetHttp.default)
        }
    }

    @Test
    fun rejectsTrustedCertificateForAnotherHost() {
        assertThrows(SSLPeerUnverifiedException::class.java) {
            checkConnection("TLSv1.3", "X25519MLKEM768", trusted, "localhost")
        }
    }

    private fun checkConnection(protocol: String, group: String, http: SoulbeetHttp, host: String = "127.0.0.1") {
        val address = InetAddress.getByName("127.0.0.1")
        server.serverSocketFactory.createServerSocket(0, 1, address).use { listener ->
            val serve = FutureTask {
                (listener.accept() as SSLSocket).use { socket ->
                    socket.soTimeout = 5000
                    socket.enabledProtocols = arrayOf(protocol)
                    Conscrypt.setNamedGroups(socket, arrayOf(group))
                    socket.startHandshake()
                    assertEquals(protocol, socket.session.protocol)
                    val input = socket.inputStream.bufferedReader()
                    assertEquals("GET /api/auth/options HTTP/1.1", input.readLine())
                    while (!input.readLine().isNullOrEmpty()) Unit
                    socket.outputStream.write("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".toByteArray())
                }
            }
            thread(isDaemon = true) { serve.run() }
            val client = http.newBuilder()
                .dns(object : okhttp3.Dns {
                    override fun lookup(hostname: String) = listOf(address)
                })
                .proxy(Proxy.NO_PROXY)
                .callTimeout(5, TimeUnit.SECONDS)
                .build()
            val request = Request.Builder().url("https://$host:${listener.localPort}/api/auth/options").build()
            client.newCall(request).execute().use { assertEquals("{}", it.body?.string()) }
            serve.get(5, TimeUnit.SECONDS)
        }
    }
}
