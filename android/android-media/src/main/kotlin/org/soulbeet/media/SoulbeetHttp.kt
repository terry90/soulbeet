package org.soulbeet.media

import okhttp3.OkHttpClient
import org.conscrypt.Conscrypt
import java.security.KeyStore
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

class SoulbeetHttp internal constructor(private val trustManager: X509TrustManager) {
    private val sockets = SSLContext.getInstance("TLS", Conscrypt.newProvider()).apply {
        init(null, arrayOf(trustManager), null)
    }.socketFactory

    fun newBuilder(): OkHttpClient.Builder =
        OkHttpClient.Builder().sslSocketFactory(sockets, trustManager)

    companion object {
        // Keep Android's trust policy and leave the process-wide security providers alone.
        val default by lazy {
            val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
            factory.init(null as KeyStore?)
            SoulbeetHttp(factory.trustManagers.filterIsInstance<X509TrustManager>().single())
        }
    }
}
