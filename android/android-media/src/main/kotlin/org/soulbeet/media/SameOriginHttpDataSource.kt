package org.soulbeet.media

import android.net.Uri
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSourceException
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.HttpUtil
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import java.io.IOException
import java.io.InputStream
import java.io.InterruptedIOException
import java.util.concurrent.TimeUnit

/**
 * Media3 [HttpDataSource] for authenticated streams that only follows redirects within the exact
 * same origin (scheme, canonical host, and effective port) and under the initial URL's
 * `<server_base_path>/api/navidrome-proxy` path, like the Rust client. Other redirects are blocked
 * before connecting so `Cookie` and `Authorization` headers never reach another host or a service
 * co-hosted on the same origin.
 */
@UnstableApi
internal class SameOriginHttpDataSource(
    private val client: OkHttpClient,
    private val userAgent: String,
    private val defaultRequestProperties: HttpDataSource.RequestProperties = HttpDataSource.RequestProperties(),
) : BaseDataSource(/* isNetwork = */ true), HttpDataSource {

    private val requestProperties = HttpDataSource.RequestProperties()
    private var dataSpec: DataSpec? = null
    private var response: Response? = null
    private var responseByteStream: InputStream? = null
    private var opened = false
    private var bytesToRead: Long = C.LENGTH_UNSET.toLong()
    private var bytesRead: Long = 0L

    override fun getUri(): Uri? =
        response?.request?.url?.toString()?.let(Uri::parse) ?: dataSpec?.uri

    override fun getResponseCode(): Int = response?.code ?: -1

    override fun getResponseHeaders(): Map<String, List<String>> =
        response?.headers?.toMultimap() ?: emptyMap()

    override fun setRequestProperty(name: String, value: String) {
        requestProperties.set(name, value)
    }

    override fun clearRequestProperty(name: String) {
        requestProperties.remove(name)
    }

    override fun clearAllRequestProperties() {
        requestProperties.clear()
    }

    override fun open(dataSpec: DataSpec): Long {
        this.dataSpec = dataSpec
        bytesRead = 0L
        bytesToRead = 0L
        transferInitializing(dataSpec)

        val initialUrl = dataSpec.uri.toString().toHttpUrlOrNull()
            ?: throw HttpDataSource.HttpDataSourceException(
                "Invalid stream URL: ${dataSpec.uri}",
                dataSpec,
                PlaybackException.ERROR_CODE_IO_UNSPECIFIED,
                HttpDataSource.HttpDataSourceException.TYPE_OPEN,
            )

        val resp = executeWithSameOriginRedirects(initialUrl, dataSpec)
        response = resp
        val responseCode = resp.code
        val responseBody = resp.body

        if (!resp.isSuccessful) {
            val errorHeaders = resp.headers.toMultimap()
            val errorBody = runCatching { responseBody?.bytes() }.getOrNull() ?: ByteArray(0)
            closeConnectionQuietly()
            if (responseCode == 416) {
                val documentSize = HttpUtil.getDocumentSize(resp.header("Content-Range"))
                if (dataSpec.position == documentSize) {
                    opened = true
                    transferStarted(dataSpec)
                    return if (dataSpec.length != C.LENGTH_UNSET.toLong()) dataSpec.length else 0L
                }
            }
            val cause = if (responseCode == 416) {
                DataSourceException(PlaybackException.ERROR_CODE_IO_READ_POSITION_OUT_OF_RANGE)
            } else {
                null
            }
            throw HttpDataSource.InvalidResponseCodeException(
                responseCode,
                resp.message,
                cause,
                errorHeaders,
                dataSpec,
                errorBody,
            )
        }

        val inputStream = responseBody?.byteStream()
            ?: run {
                closeConnectionQuietly()
                throw HttpDataSource.HttpDataSourceException(
                    IOException("Empty HTTP response body"),
                    dataSpec,
                    PlaybackException.ERROR_CODE_IO_UNSPECIFIED,
                    HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                )
            }
        responseByteStream = inputStream

        val bytesToSkip = if (responseCode == 200 && dataSpec.position != 0L) dataSpec.position else 0L
        bytesToRead = if (dataSpec.length != C.LENGTH_UNSET.toLong()) {
            dataSpec.length
        } else {
            val contentLength = HttpUtil.getContentLength(
                resp.header("Content-Length"),
                resp.header("Content-Range"),
            )
            if (contentLength != C.LENGTH_UNSET.toLong()) {
                (contentLength - bytesToSkip).coerceAtLeast(0L)
            } else {
                C.LENGTH_UNSET.toLong()
            }
        }

        opened = true
        transferStarted(dataSpec)

        try {
            skipFully(bytesToSkip, dataSpec)
        } catch (e: HttpDataSource.HttpDataSourceException) {
            closeConnectionQuietly()
            throw e
        }

        return bytesToRead
    }

    private fun executeWithSameOriginRedirects(initialUrl: HttpUrl, dataSpec: DataSpec): Response {
        var currentUrl = initialUrl
        var redirects = 0
        while (true) {
            val req = buildRequest(currentUrl, dataSpec)
            val resp = try {
                client.newCall(req).execute()
            } catch (e: IOException) {
                throw HttpDataSource.HttpDataSourceException.createForIOException(
                    e,
                    dataSpec,
                    HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                )
            }

            if (resp.code in REDIRECT_CODES) {
                val location = resp.header("Location")
                resp.close()
                if (location.isNullOrBlank()) {
                    throw HttpDataSource.HttpDataSourceException(
                        "Redirect missing Location header",
                        dataSpec,
                        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
                        HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                    )
                }
                if (++redirects > MAX_REDIRECTS) {
                    throw HttpDataSource.HttpDataSourceException(
                        "Too many redirects ($redirects)",
                        dataSpec,
                        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
                        HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                    )
                }
                val resolved = currentUrl.resolve(location)
                    ?: throw HttpDataSource.HttpDataSourceException(
                        "Invalid redirect Location: $location",
                        dataSpec,
                        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
                        HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                    )
                if (!isSameOrigin(initialUrl, resolved)) {
                    throw HttpDataSource.HttpDataSourceException(
                        "Blocked cross-origin redirect from ${originLabel(initialUrl)} to ${originLabel(resolved)}",
                        dataSpec,
                        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
                        HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                    )
                }
                val proxyBase = proxyServerBase(initialUrl)
                if (proxyBase == null || !isSoulbeetProxyUrl(resolved.toString(), proxyBase)) {
                    throw HttpDataSource.HttpDataSourceException(
                        "Blocked redirect outside the Soulbeet proxy from ${initialUrl.encodedPath} to ${resolved.encodedPath}",
                        dataSpec,
                        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
                        HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                    )
                }
                currentUrl = resolved
                continue
            }
            return resp
        }
    }

    private fun buildRequest(url: HttpUrl, dataSpec: DataSpec): Request {
        val builder = Request.Builder().url(url)
        var hasUserAgent = false
        for ((name, value) in defaultRequestProperties.snapshot) {
            if (name.equals("User-Agent", ignoreCase = true)) hasUserAgent = true
            builder.header(name, value)
        }
        for ((name, value) in requestProperties.snapshot) {
            if (name.equals("User-Agent", ignoreCase = true)) hasUserAgent = true
            builder.header(name, value)
        }
        for ((name, value) in dataSpec.httpRequestHeaders) {
            if (name.equals("User-Agent", ignoreCase = true)) hasUserAgent = true
            builder.header(name, value)
        }
        val rangeHeader = HttpUtil.buildRangeRequestHeader(dataSpec.position, dataSpec.length)
        if (rangeHeader != null) {
            builder.header("Range", rangeHeader)
        }
        if (userAgent.isNotEmpty() && !hasUserAgent) {
            builder.header("User-Agent", userAgent)
        }
        if (!dataSpec.isFlagSet(DataSpec.FLAG_ALLOW_GZIP)) {
            builder.header("Accept-Encoding", "identity")
        }
        val method = DataSpec.getStringForHttpMethod(dataSpec.httpMethod)
        return builder.method(method, null).build()
    }

    private fun skipFully(bytesToSkip: Long, dataSpec: DataSpec) {
        if (bytesToSkip == 0L) return
        val input = responseByteStream ?: return
        val skipBuffer = ByteArray(4096)
        var remaining = bytesToSkip
        while (remaining > 0L) {
            if (Thread.currentThread().isInterrupted) {
                throw HttpDataSource.HttpDataSourceException(
                    InterruptedIOException(),
                    dataSpec,
                    PlaybackException.ERROR_CODE_IO_UNSPECIFIED,
                    HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                )
            }
            val read = try {
                input.read(skipBuffer, 0, minOf(remaining, skipBuffer.size.toLong()).toInt())
            } catch (e: IOException) {
                throw HttpDataSource.HttpDataSourceException.createForIOException(
                    e,
                    dataSpec,
                    HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                )
            }
            if (read == -1) {
                throw HttpDataSource.HttpDataSourceException(
                    dataSpec,
                    PlaybackException.ERROR_CODE_IO_READ_POSITION_OUT_OF_RANGE,
                    HttpDataSource.HttpDataSourceException.TYPE_OPEN,
                )
            }
            remaining -= read
            bytesTransferred(read)
        }
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        var readLength = length
        if (bytesToRead != C.LENGTH_UNSET.toLong()) {
            val remaining = bytesToRead - bytesRead
            if (remaining == 0L) return C.RESULT_END_OF_INPUT
            readLength = minOf(readLength.toLong(), remaining).toInt()
        }
        val input = responseByteStream ?: return C.RESULT_END_OF_INPUT
        val read = try {
            input.read(buffer, offset, readLength)
        } catch (e: IOException) {
            throw HttpDataSource.HttpDataSourceException.createForIOException(
                e,
                requireNotNull(dataSpec),
                HttpDataSource.HttpDataSourceException.TYPE_READ,
            )
        }
        if (read == -1) return C.RESULT_END_OF_INPUT
        bytesRead += read
        bytesTransferred(read)
        return read
    }

    override fun close() {
        if (opened) {
            opened = false
            transferEnded()
            closeConnectionQuietly()
        }
        dataSpec = null
    }

    private fun closeConnectionQuietly() {
        runCatching { responseByteStream?.close() }
        responseByteStream = null
        runCatching { response?.close() }
        response = null
    }

    class Factory(
        private val userAgent: String = "SoulbeetAndroid/1.0",
        connectTimeoutMs: Int = DEFAULT_CONNECT_TIMEOUT_MS,
        readTimeoutMs: Int = DEFAULT_READ_TIMEOUT_MS,
        baseClient: OkHttpClient? = null,
    ) : HttpDataSource.Factory {

        private val defaultRequestProperties = HttpDataSource.RequestProperties()
        private val client: OkHttpClient = (baseClient?.newBuilder() ?: OkHttpClient.Builder())
            .connectTimeout(connectTimeoutMs.toLong(), TimeUnit.MILLISECONDS)
            .readTimeout(readTimeoutMs.toLong(), TimeUnit.MILLISECONDS)
            .followRedirects(false)
            .followSslRedirects(false)
            .build()

        override fun setDefaultRequestProperties(
            defaultRequestProperties: MutableMap<String, String>,
        ): HttpDataSource.Factory {
            this.defaultRequestProperties.clearAndSet(defaultRequestProperties)
            return this
        }

        override fun createDataSource(): HttpDataSource =
            SameOriginHttpDataSource(
                client = client,
                userAgent = userAgent,
                defaultRequestProperties = defaultRequestProperties,
            )
    }

    companion object {
        private const val MAX_REDIRECTS = 5
        private const val PROXY_PATH = "/api/navidrome-proxy"
        private const val DEFAULT_CONNECT_TIMEOUT_MS = 15_000
        private const val DEFAULT_READ_TIMEOUT_MS = 60_000
        private val REDIRECT_CODES = setOf(301, 302, 303, 307, 308)

        internal fun isSameOrigin(origin: HttpUrl, target: HttpUrl): Boolean =
            origin.scheme == target.scheme &&
                origin.host == target.host &&
                origin.port == target.port

        internal fun originLabel(url: HttpUrl): String {
            val host = if (':' in url.host) "[${url.host}]" else url.host
            return "${url.scheme}://$host:${url.port}"
        }

        /**
         * The Soulbeet server base [url] was built from: its origin plus the path before its last
         * `/api/navidrome-proxy` segment. Null when [url] is not a Soulbeet proxy URL.
         */
        internal fun proxyServerBase(url: HttpUrl): String? {
            val path = url.encodedPath
            val proxyStart = path.lastIndexOf(PROXY_PATH)
            if (proxyStart < 0) return null
            val base = url.newBuilder()
                .encodedPath(path.substring(0, proxyStart).ifEmpty { "/" })
                .query(null)
                .fragment(null)
                .build()
                .toString()
            return base.takeIf { isSoulbeetProxyUrl(url.toString(), it) }
        }
    }
}
