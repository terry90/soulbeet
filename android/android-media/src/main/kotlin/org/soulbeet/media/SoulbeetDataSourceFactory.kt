package org.soulbeet.media

import android.content.Context
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.ContentDataSource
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
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.io.File
import java.io.IOException
import java.io.InterruptedIOException

/**
 * Thrown by [SoulbeetDataSource] when offline mode is active and the requested track is not
 * present in the local offline cache. Allows [SoulbeetMediaLibraryService] to distinguish offline
 * cache misses from generic decode/IO failures when deciding whether to skip to the next cached item.
 */
class OfflineTrackUnavailableException(
    message: String,
    cause: Throwable? = null,
) : IOException(message, cause)

// Pin the byte layout, but never retain session headers across opens.
internal class PinnedSource(resolved: FfiPlaybackSource) {
    val requiresSession = resolved is FfiPlaybackSource.StreamUrl && resolved.headers.isNotEmpty()
    val source = when (resolved) {
        is FfiPlaybackSource.StreamUrl -> resolved.copy(headers = emptyList())
        is FfiPlaybackSource.LocalFile -> resolved
    }
}

// A slow loader can finish after a later seek has already started a new period.
internal class PlaybackPeriod(val trackId: String, val generation: Long, val offsetSecs: Int) {
    @Volatile var pin: PinnedSource? = null
}

/**
 * Media3 [DataSource.Factory] backed by `lib/client-core`'s offline-first [CoreClient.resolvePlaybackSource].
 *
 * Track URIs use the internal scheme `soulbeet://track/<trackId>`. When ExoPlayer opens a track on
 * its background loader thread:
 * - [FfiPlaybackSource.LocalFile] reads private files via [FileDataSource] and documents in
 *   the listener's chosen folder via [ContentDataSource].
 * - [FfiPlaybackSource.StreamUrl] without custom headers streams via [DefaultHttpDataSource] with
 *   cross-protocol redirects disabled; streams carrying custom auth headers in
 *   [FfiPlaybackSource.StreamUrl.headers] stream via [SameOriginHttpDataSource], which injects
 *   those headers and blocks cross-origin redirects (scheme, host, or port changes) and redirects
 *   that leave the Soulbeet proxy path, so session credentials never reach another service.
 * - Resolved sources are pinned per track on `dataSpec.position == 0` so mid-track HTTP Range seeks
 *   always hit the same byte-stream layout even if quality settings change or offline caching
 *   completes mid-playback.
 */
@OptIn(UnstableApi::class)
class SoulbeetDataSourceFactory(
    context: Context,
    private val coreProvider: () -> CoreClient?,
    private val qualityProfileProvider: () -> FfiAudioQualityProfile = {
        FfiAudioQualityProfile.CellularOpus160
    },
    private val httpDataSourceFactory: HttpDataSource.Factory = DefaultHttpDataSource.Factory()
        .setUserAgent("SoulbeetAndroid/1.0")
        .setConnectTimeoutMs(DEFAULT_CONNECT_TIMEOUT_MS)
        .setReadTimeoutMs(DEFAULT_READ_TIMEOUT_MS)
        .setAllowCrossProtocolRedirects(false),
    private val authenticatedHttpDataSourceFactory: HttpDataSource.Factory = SameOriginHttpDataSource.Factory(
        userAgent = "SoulbeetAndroid/1.0",
        connectTimeoutMs = DEFAULT_CONNECT_TIMEOUT_MS,
        readTimeoutMs = DEFAULT_READ_TIMEOUT_MS,
    ),
    private val onResolvedOfflineState: ((trackId: String, isLocalFile: Boolean) -> Unit)? = null,
) : DataSource.Factory {

    private val appContext = context.applicationContext

    private val periods = object : LinkedHashMap<String, PlaybackPeriod>(
        MAX_PINNED_SOURCES,
        0.75f,
        true,
    ) {
        override fun removeEldestEntry(
            eldest: MutableMap.MutableEntry<String, PlaybackPeriod>?,
        ): Boolean = size > MAX_PINNED_SOURCES
    }

    private val timeOffsetOverrides = mutableMapOf<String, Int>()
    private var generation = 0L

    @Synchronized
    internal fun getPinnedSource(trackId: String): PinnedSource? = periods[trackId]?.pin

    @Synchronized
    private fun periodFor(trackId: String, previous: PlaybackPeriod?, position: Long): PlaybackPeriod {
        if (previous != null && previous.trackId == trackId && previous.generation == generation) {
            return previous
        }
        if (position > 0L) periods[trackId]?.let { return it }
        return PlaybackPeriod(trackId, generation, timeOffsetOverrides.remove(trackId) ?: 0).also {
            periods[trackId] = it
        }
    }

    @Synchronized
    private fun isCurrentPeriod(trackId: String, period: PlaybackPeriod): Boolean =
        periods[trackId] === period

    @Synchronized
    fun clearAllPinnedSources() {
        generation++
        periods.clear()
        timeOffsetOverrides.clear()
    }

    @Synchronized
    fun isPinnedLocalFile(trackId: String): Boolean? =
        periods[trackId]?.pin?.let { it.source is FfiPlaybackSource.LocalFile }

    @Synchronized
    fun setTimeOffsetOverride(trackId: String, offsetSecs: Int) {
        if (trackId.isBlank()) return
        periods.remove(trackId)
        if (offsetSecs > 0) {
            timeOffsetOverrides[trackId] = offsetSecs
        } else {
            timeOffsetOverrides.remove(trackId)
        }
    }

    @Synchronized
    fun clearTimeOffsetOverride(trackId: String) {
        timeOffsetOverrides.remove(trackId)
    }

    @Synchronized
    fun clearAllTimeOffsetOverrides() {
        timeOffsetOverrides.clear()
    }

    override fun createDataSource(): DataSource =
        SoulbeetDataSource(
            context = appContext,
            coreProvider = coreProvider,
            qualityProfileProvider = qualityProfileProvider,
            httpDataSourceFactory = httpDataSourceFactory,
            authenticatedHttpDataSourceFactory = authenticatedHttpDataSourceFactory,
            periodFor = ::periodFor,
            isCurrentPeriod = ::isCurrentPeriod,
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
            val query = parsed.encodedQuery?.split('&')
                ?.filterNot { Uri.decode(it.substringBefore('=')) == "timeOffset" }
                ?.joinToString("&")
            return parsed.buildUpon()
                .encodedQuery(query)
                .appendQueryParameter("timeOffset", offsetSecs.toString())
                .build()
        }
    }
}

@OptIn(UnstableApi::class)
internal class SoulbeetDataSource(
    private val context: Context,
    private val coreProvider: () -> CoreClient?,
    private val qualityProfileProvider: () -> FfiAudioQualityProfile,
    private val httpDataSourceFactory: HttpDataSource.Factory,
    private val authenticatedHttpDataSourceFactory: HttpDataSource.Factory,
    private val periodFor: (String, PlaybackPeriod?, Long) -> PlaybackPeriod = { id, _, _ -> PlaybackPeriod(id, 0L, 0) },
    private val isCurrentPeriod: (String, PlaybackPeriod) -> Boolean = { _, _ -> true },
    private val onResolvedOfflineState: ((trackId: String, isLocalFile: Boolean) -> Unit)? = null,
) : DataSource {

    private val transferListeners = mutableListOf<TransferListener>()
    private var activeDelegate: DataSource? = null
    // Media3 reuses this data source for byte-zero retries within one progressive period.
    private var activePeriod: PlaybackPeriod? = null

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
        val trackId = SoulbeetDataSourceFactory.extractTrackIdFromUri(uri)
        val length = try {
            delegate.open(resolvedSpec)
        } catch (e: Exception) {
            runCatching { delegate.close() }
            activeDelegate = null
            // Permission may have been revoked or the card removed since the core's check.
            if (delegate is ContentDataSource &&
                (e is IOException || e is SecurityException || e is IllegalArgumentException)
            ) {
                if (trackId != null) invalidateLocalSource(trackId)
                throw OfflineTrackUnavailableException("Unable to read downloaded audio", e)
            }
            throw e
        }
        val period = activePeriod
        if (trackId != null && period != null && isCurrentPeriod(trackId, period)) {
            val local = delegate is FileDataSource || delegate is ContentDataSource
            runCatching { onResolvedOfflineState?.invoke(trackId, local) }
        }
        return length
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

    private fun invalidateLocalSource(trackId: String) {
        val period = activePeriod ?: return
        period.pin = null
        if (!isCurrentPeriod(trackId, period)) return
        runCatching { onResolvedOfflineState?.invoke(trackId, false) }
    }

    // A nonzero seek bypasses the core lookup. Check the original document is still
    // readable before reusing its byte offsets, just as we do for private files.
    private fun canReopen(path: String): Boolean {
        val uri = path.offlineDocumentUri() ?: return File(path).run { isFile && canRead() }
        return try {
            context.contentResolver.openFileDescriptor(uri, "r")?.use { it.statSize != 0L } == true
        } catch (_: IOException) {
            false
        } catch (_: SecurityException) {
            false
        } catch (_: IllegalArgumentException) {
            false
        }
    }

    private fun currentSessionHeaders(core: CoreClient, url: String, dataSpec: DataSpec): List<FfiHttpHeader> {
        val headers = try {
            runBlocking {
                withTimeoutOrNull(RESOLVE_SOURCE_TIMEOUT_MS) { core.playbackSessionHeaders(url) }
            }
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            throw InterruptedIOException("Interrupted while checking playback session").apply { initCause(e) }
        } catch (e: Exception) {
            throw IOException("Could not check playback session", e)
        } ?: throw IOException("Timed out checking playback session")
        if (core.isOfflineOnly()) throw OfflineTrackUnavailableException("Offline mode enabled during seek")
        if (headers.isEmpty()) throw StreamPolicyException("Playback session unavailable", dataSpec)
        return headers
    }

    internal fun resolveSoulbeetSource(dataSpec: DataSpec): Pair<DataSource, DataSpec> {
        val trackId = SoulbeetDataSourceFactory.extractTrackIdFromUri(dataSpec.uri)
            ?: throw IOException("Invalid Soulbeet track URI: ${dataSpec.uri}")

        // Claim the offset before waiting for the core, so a newer seek cannot be consumed here.
        val period = periodFor(trackId, activePeriod, dataSpec.position)
        activePeriod = period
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
        val pinned = period.pin?.takeIf { pin ->
            when (val candidate = pin.source) {
                is FfiPlaybackSource.LocalFile -> canReopen(candidate.path).also { readable ->
                    if (!readable) invalidateLocalSource(trackId)
                }
                is FfiPlaybackSource.StreamUrl -> !offlineOnly
            }
        }

        val source = pinned?.source ?: run {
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
            // An offset transcode has its own byte layout, including the Ogg end-of-stream probe.
            val effective = if (resolved is FfiPlaybackSource.StreamUrl && period.offsetSecs > 0) {
                val uri = SoulbeetDataSourceFactory.applyTimeOffsetQueryParam(resolved.url, period.offsetSecs)
                resolved.copy(url = uri.toString())
            } else {
                resolved
            }
            period.pin = PinnedSource(effective)
            effective
        }

        return when (source) {
            is FfiPlaybackSource.LocalFile -> {
                val document = source.path.offlineDocumentUri()
                val spec = dataSpec.buildUpon()
                    .setUri(document ?: Uri.fromFile(File(source.path)))
                    .build()
                val local = if (document == null) FileDataSource() else ContentDataSource(context)
                local to spec
            }

            is FfiPlaybackSource.StreamUrl -> {
                val headers = if (pinned?.requiresSession == true) {
                    currentSessionHeaders(core, source.url, dataSpec)
                } else {
                    source.headers
                }
                val factory = if (headers.isNotEmpty()) {
                    authenticatedHttpDataSourceFactory
                } else {
                    httpDataSourceFactory
                }
                val httpSource = factory.createDataSource()
                for (header in headers) {
                    httpSource.setRequestProperty(header.name, header.value)
                }
                val spec = dataSpec.buildUpon()
                    .setUri(Uri.parse(source.url))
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
