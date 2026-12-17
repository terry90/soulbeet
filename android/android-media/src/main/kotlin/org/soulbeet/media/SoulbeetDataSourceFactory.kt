package org.soulbeet.media

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.FileDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.TransferListener
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.io.File
import java.io.IOException
import java.io.InterruptedIOException
import java.util.concurrent.ConcurrentHashMap

/**
 * Thrown by [SoulbeetDataSource] when offline mode is active and the requested track is not
 * present in the local offline cache. Allows [SoulbeetMediaLibraryService] to distinguish offline
 * cache misses from generic decode/IO failures when deciding whether to skip to the next cached item.
 */
class OfflineTrackUnavailableException(
    message: String,
    cause: Throwable? = null,
) : IOException(message, cause)

/**
 * Media3 [DataSource.Factory] backed by `lib/client-core`'s offline-first [CoreClient.resolvePlaybackSource].
 *
 * Track URIs use the internal scheme `soulbeet://track/<trackId>`. When ExoPlayer opens a track on
 * its background loader thread:
 * - [FfiPlaybackSource.LocalFile] streams directly from disk via [FileDataSource] (zero network).
 * - [FfiPlaybackSource.StreamUrl] streams via [DefaultHttpDataSource], injecting every custom HTTP
 *   header returned in [FfiPlaybackSource.StreamUrl.headers] and disabling cross-protocol redirects
 *   so Subsonic query credentials and auth headers are never leaked across HTTPS -> HTTP redirects.
 * - Resolved sources are pinned per track on `dataSpec.position == 0` so mid-track HTTP Range seeks
 *   always hit the same byte-stream layout even if quality settings change or offline caching
 *   completes mid-playback.
 */
@OptIn(UnstableApi::class)
class SoulbeetDataSourceFactory(
    private val coreProvider: () -> CoreClient?,
    private val qualityProfileProvider: () -> FfiAudioQualityProfile = {
        FfiAudioQualityProfile.CellularOpus160
    },
    private val httpDataSourceFactory: HttpDataSource.Factory = DefaultHttpDataSource.Factory()
        .setUserAgent("SoulbeetAndroid/1.0")
        .setConnectTimeoutMs(DEFAULT_CONNECT_TIMEOUT_MS)
        .setReadTimeoutMs(DEFAULT_READ_TIMEOUT_MS)
        .setAllowCrossProtocolRedirects(false),
    private val authenticatedHttpDataSourceFactory: HttpDataSource.Factory = DefaultHttpDataSource.Factory()
        .setUserAgent("SoulbeetAndroid/1.0")
        .setConnectTimeoutMs(DEFAULT_CONNECT_TIMEOUT_MS)
        .setReadTimeoutMs(DEFAULT_READ_TIMEOUT_MS)
        .setAllowCrossProtocolRedirects(false),
    private val onResolvedOfflineState: ((trackId: String, isLocalFile: Boolean) -> Unit)? = null,
) : DataSource.Factory {

    private val pinnedSources = object : LinkedHashMap<String, FfiPlaybackSource>(
        MAX_PINNED_SOURCES,
        0.75f,
        true,
    ) {
        override fun removeEldestEntry(
            eldest: MutableMap.MutableEntry<String, FfiPlaybackSource>?,
        ): Boolean = size > MAX_PINNED_SOURCES
    }

    private val timeOffsetOverrides = ConcurrentHashMap<String, Int>()

    @Synchronized
    internal fun getPinnedSource(trackId: String): FfiPlaybackSource? = pinnedSources[trackId]

    @Synchronized
    internal fun putPinnedSource(trackId: String, source: FfiPlaybackSource) {
        pinnedSources[trackId] = source
    }

    @Synchronized
    fun clearPinnedSource(trackId: String) {
        pinnedSources.remove(trackId)
    }

    @Synchronized
    fun isPinnedLocalFile(trackId: String): Boolean? =
        pinnedSources[trackId]?.let { it is FfiPlaybackSource.LocalFile }

    fun setTimeOffsetOverride(trackId: String, offsetSecs: Int) {
        if (trackId.isBlank()) return
        if (offsetSecs > 0) {
            timeOffsetOverrides[trackId] = offsetSecs
        } else {
            timeOffsetOverrides.remove(trackId)
        }
    }

    fun clearTimeOffsetOverride(trackId: String) {
        if (trackId.isBlank()) return
        timeOffsetOverrides.remove(trackId)
    }

    fun clearAllTimeOffsetOverrides() {
        timeOffsetOverrides.clear()
    }

    internal fun getTimeOffsetOverride(trackId: String): Int =
        timeOffsetOverrides[trackId] ?: 0

    internal fun consumeTimeOffsetOverride(trackId: String): Int {
        if (trackId.isBlank()) return 0
        return timeOffsetOverrides.remove(trackId) ?: 0
    }

    override fun createDataSource(): DataSource =
        SoulbeetDataSource(
            coreProvider = coreProvider,
            qualityProfileProvider = qualityProfileProvider,
            httpDataSourceFactory = httpDataSourceFactory,
            authenticatedHttpDataSourceFactory = authenticatedHttpDataSourceFactory,
            getPinnedSource = ::getPinnedSource,
            putPinnedSource = ::putPinnedSource,
            consumeTimeOffsetOverride = ::consumeTimeOffsetOverride,
            clearTimeOffsetOverride = ::clearTimeOffsetOverride,
            onResolvedOfflineState = onResolvedOfflineState,
        )

    companion object {
        const val SCHEME_SOULBEET: String = "soulbeet"
        const val HOST_TRACK: String = "track"
        internal const val PARAM_OFFLINE: String = "offline"
        private const val DEFAULT_CONNECT_TIMEOUT_MS: Int = 15_000
        private const val DEFAULT_READ_TIMEOUT_MS: Int = 60_000
        private const val MAX_PINNED_SOURCES: Int = 16

        fun trackUri(trackId: String): Uri =
            Uri.Builder()
                .scheme(SCHEME_SOULBEET)
                .authority(HOST_TRACK)
                .appendPath(trackId)
                .build()

        fun extractTrackIdFromUri(uri: Uri): String? {
            if (uri.scheme != SCHEME_SOULBEET || uri.authority != HOST_TRACK) return null
            return uri.pathSegments.firstOrNull()?.takeIf { it.isNotBlank() }
        }

        internal fun applyTimeOffsetQueryParam(rawUrl: String, offsetSecs: Int): Uri {
            val parsed = Uri.parse(rawUrl)
            if (offsetSecs <= 0) return parsed
            val builder = parsed.buildUpon().clearQuery()
            for (name in parsed.queryParameterNames) {
                if (name == "timeOffset") continue
                for (value in parsed.getQueryParameters(name)) {
                    builder.appendQueryParameter(name, value)
                }
            }
            builder.appendQueryParameter("timeOffset", offsetSecs.toString())
            return builder.build()
        }
    }
}

@OptIn(UnstableApi::class)
internal class SoulbeetDataSource(
    private val coreProvider: () -> CoreClient?,
    private val qualityProfileProvider: () -> FfiAudioQualityProfile,
    private val httpDataSourceFactory: HttpDataSource.Factory,
    private val authenticatedHttpDataSourceFactory: HttpDataSource.Factory,
    private val getPinnedSource: (String) -> FfiPlaybackSource? = { null },
    private val putPinnedSource: (String, FfiPlaybackSource) -> Unit = { _, _ -> },
    private val consumeTimeOffsetOverride: (String) -> Int = { 0 },
    private val clearTimeOffsetOverride: (String) -> Unit = {},
    private val onResolvedOfflineState: ((trackId: String, isLocalFile: Boolean) -> Unit)? = null,
) : DataSource {

    private val transferListeners = mutableListOf<TransferListener>()
    private var activeDelegate: DataSource? = null

    override fun addTransferListener(transferListener: TransferListener) {
        transferListeners.add(transferListener)
        activeDelegate?.addTransferListener(transferListener)
    }

    override fun open(dataSpec: DataSpec): Long {
        close()

        val uri = dataSpec.uri
        val (delegate, resolvedSpec) = when (uri.scheme) {
            SoulbeetDataSourceFactory.SCHEME_SOULBEET -> resolveSoulbeetSource(dataSpec)
            "file" -> FileDataSource() to dataSpec
            "http", "https" -> httpDataSourceFactory.createDataSource() to dataSpec
            else -> throw IOException("Unsupported playback URI scheme: ${uri.scheme}")
        }

        for (listener in transferListeners) {
            delegate.addTransferListener(listener)
        }
        activeDelegate = delegate
        return try {
            delegate.open(resolvedSpec)
        } catch (e: Exception) {
            runCatching { delegate.close() }
            activeDelegate = null
            throw e
        }
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        val delegate = activeDelegate ?: return C.RESULT_END_OF_INPUT
        return delegate.read(buffer, offset, length)
    }

    override fun getUri(): Uri? = activeDelegate?.uri

    override fun getResponseHeaders(): Map<String, List<String>> =
        activeDelegate?.responseHeaders ?: emptyMap()

    override fun close() {
        val delegate = activeDelegate
        activeDelegate = null
        delegate?.close()
    }

    internal fun resolveSoulbeetSource(dataSpec: DataSpec): Pair<DataSource, DataSpec> {
        val trackId = SoulbeetDataSourceFactory.extractTrackIdFromUri(dataSpec.uri)
            ?: throw IOException("Invalid Soulbeet track URI: ${dataSpec.uri}")

        val core = coreProvider() ?: try {
            runBlocking {
                withTimeoutOrNull(CORE_AWAIT_TIMEOUT_MS) {
                    SoulbeetCoreProvider.awaitOrNull(CORE_AWAIT_TIMEOUT_MS)
                }
            }
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            throw InterruptedIOException("Interrupted while awaiting SoulbeetCoreProvider for '$trackId'").apply {
                initCause(e)
            }
        } ?: throw IOException("SoulbeetCoreProvider is not initialized")

        // A seek can reopen an online queue item after Offline Only was enabled.
        // Check the current preference before reusing a pinned HTTP source.
        val offlineOnly = core.isOfflineOnly() ||
            dataSpec.uri.getBooleanQueryParameter(SoulbeetDataSourceFactory.PARAM_OFFLINE, false)
        val pinned = if (dataSpec.position > 0L) {
            getPinnedSource(trackId)?.takeUnless { candidate ->
                (candidate is FfiPlaybackSource.LocalFile && !File(candidate.path).isFile) ||
                    (offlineOnly && candidate is FfiPlaybackSource.StreamUrl)
            }
        } else {
            null
        }

        val source = pinned ?: run {
            val resolved = try {
                runBlocking {
                    withTimeoutOrNull(RESOLVE_SOURCE_TIMEOUT_MS) {
                        core.resolvePlaybackSourceWithOffline(trackId, qualityProfileProvider(), offlineOnly)
                    }
                }
            } catch (e: InterruptedException) {
                Thread.currentThread().interrupt()
                throw InterruptedIOException("Interrupted while resolving playback source for '$trackId'").apply {
                    initCause(e)
                }
            } catch (e: FfiException.Offline) {
                throw OfflineTrackUnavailableException(
                    "Track '$trackId' is not cached offline: ${e.message}",
                    e,
                )
            } catch (e: Exception) {
                throw IOException("Failed to resolve playback source for track '$trackId': ${e.message}", e)
            } ?: throw IOException("Timed out resolving playback source for track '$trackId'")

            // The download may have been evicted after the head unit built its queue.
            if (resolved is FfiPlaybackSource.StreamUrl && (offlineOnly || core.isOfflineOnly())) {
                throw OfflineTrackUnavailableException("Download no longer available for '$trackId'")
            }
            putPinnedSource(trackId, resolved)
            resolved
        }

        runCatching {
            onResolvedOfflineState?.invoke(trackId, source is FfiPlaybackSource.LocalFile)
        }

        return when (source) {
            is FfiPlaybackSource.LocalFile -> {
                clearTimeOffsetOverride(trackId)
                val file = File(source.path)
                val spec = dataSpec.buildUpon()
                    .setUri(Uri.fromFile(file))
                    .build()
                FileDataSource() to spec
            }

            is FfiPlaybackSource.StreamUrl -> {
                val factory = if (source.headers.isNotEmpty()) {
                    authenticatedHttpDataSourceFactory
                } else {
                    httpDataSourceFactory
                }
                val httpSource = factory.createDataSource()
                for (header in source.headers) {
                    httpSource.setRequestProperty(header.name, header.value)
                }
                val offsetSecs = if (dataSpec.position == 0L) {
                    consumeTimeOffsetOverride(trackId)
                } else {
                    0
                }
                val resolvedUri = if (offsetSecs > 0) {
                    SoulbeetDataSourceFactory.applyTimeOffsetQueryParam(source.url, offsetSecs)
                } else {
                    Uri.parse(source.url)
                }
                val spec = dataSpec.buildUpon()
                    .setUri(resolvedUri)
                    .build()
                httpSource to spec
            }
        }
    }

    companion object {
        private const val CORE_AWAIT_TIMEOUT_MS: Long = 5_000L
        private const val RESOLVE_SOURCE_TIMEOUT_MS: Long = 10_000L
    }
}
