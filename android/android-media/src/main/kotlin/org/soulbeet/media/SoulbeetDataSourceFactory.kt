package org.soulbeet.media

import android.content.Context
import android.net.Uri
import android.util.LruCache
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.ContentDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.FileDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.TransferListener
import androidx.media3.datasource.okhttp.OkHttpDataSource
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
import java.util.concurrent.TimeUnit

/** Only the app can confirm whether a rejected proxy stream needs a new session. */
interface PlaybackSessionRecovery {
    suspend fun recoverPlaybackSession(core: CoreClient, url: String, rejected: List<FfiHttpHeader>): Boolean
}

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
internal class PlaybackPeriod(
    val trackId: String,
    val generation: Long,
    val offsetSecs: Int,
    @Volatile var profile: FfiAudioQualityProfile? = null,
    /** The server makes another format of it, also when the original is saved here. */
    @Volatile var converted: Boolean = false,
) {
    @Volatile var pin: PinnedSource? = null
    var sequential = false
    var furthestPositionMs = 0L
}

/**
 * Media3 [DataSource.Factory] backed by `lib/client-core`'s offline-first [CoreClient.resolvePlaybackSource].
 *
 * Track URIs use the internal scheme `soulbeet://track/<trackId>`. When ExoPlayer opens a track on
 * its background loader thread:
 * - [FfiPlaybackSource.LocalFile] reads private files via [FileDataSource] and documents in
 *   the listener's chosen folder via [ContentDataSource].
 * - [FfiPlaybackSource.StreamUrl] without custom headers streams via [OkHttpDataSource] with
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
    private val httpDataSourceFactory: HttpDataSource.Factory = OkHttpDataSource.Factory(
        SoulbeetHttp.default.newBuilder()
            .connectTimeout(DEFAULT_CONNECT_TIMEOUT_MS.toLong(), TimeUnit.MILLISECONDS)
            .readTimeout(DEFAULT_READ_TIMEOUT_MS.toLong(), TimeUnit.MILLISECONDS)
            .followSslRedirects(false)
            .build(),
    ).setUserAgent("SoulbeetAndroid/1.0"),
    private val authenticatedHttpDataSourceFactory: HttpDataSource.Factory = SameOriginHttpDataSource.Factory(
        userAgent = "SoulbeetAndroid/1.0",
        connectTimeoutMs = DEFAULT_CONNECT_TIMEOUT_MS,
        readTimeoutMs = DEFAULT_READ_TIMEOUT_MS,
    ),
    private val onResolvedOfflineState: ((trackId: String, isLocalFile: Boolean) -> Unit)? = null,
    /** A song without a decoder here is streamed although it is saved. The profile is the one it plays in. */
    private val onUnplayableCopy: (trackId: String, profile: FfiAudioQualityProfile) -> Unit = { _, _ -> },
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

    private val pendingPeriods = mutableMapOf<String, PlaybackPeriod>()

    /** Songs whose original this device has no decoder for, such as ALAC on most phones. */
    private val withoutDecoder = mutableSetOf<String>()
    private data class BufferKey(val url: String, val requiresSession: Boolean)
    private val buffers = LruCache<BufferKey, StreamBuffer>(MAX_PINNED_SOURCES)
    private var bufferPool = StreamBuffer.Pool()
    private var generation = 0L

    @Synchronized
    internal fun getPinnedSource(trackId: String): PinnedSource? = periods[trackId]?.pin

    @Synchronized
    internal fun enableBufferedSeeks(trackId: String, durationMs: Long): Long? {
        val period = periods[trackId] ?: return null
        if (period.pin?.source !is FfiPlaybackSource.StreamUrl) return null
        val remaining = durationMs - period.offsetSecs * 1_000L
        if (remaining <= 0L) return null
        period.sequential = true
        return remaining
    }

    @Synchronized
    internal fun isSequential(trackId: String) = periods[trackId]?.sequential == true

    @Synchronized
    internal fun canSeekInPlace(
        trackId: String,
        targetMs: Long,
        currentMs: Long,
        bufferedMs: Long,
        backBufferMs: Int,
    ): Boolean {
        val period = periods[trackId]?.takeIf { it.sequential } ?: return true
        // Moving back doesn't restore samples Media3 already discarded.
        period.furthestPositionMs = maxOf(period.furthestPositionMs, currentMs)
        return targetMs >= period.furthestPositionMs - backBufferMs && targetMs < bufferedMs
    }

    @Synchronized
    private fun periodFor(trackId: String, previous: PlaybackPeriod?, position: Long): PlaybackPeriod {
        if (previous != null && previous.trackId == trackId && previous.generation == generation) {
            return previous
        }
        if (position > 0L) periods[trackId]?.let { return it }
        val next = pendingPeriods.remove(trackId) ?: PlaybackPeriod(trackId, generation, 0)
        periods[trackId] = next
        return next
    }

    @Synchronized
    private fun bufferFor(period: PlaybackPeriod, url: String, requiresSession: Boolean): StreamBuffer? {
        if (period.generation != generation) return null
        val key = BufferKey(url, requiresSession)
        val existing = buffers.get(key)
        // A preload of the same song can own the latest pin while the previous slot still plays.
        // That slot may read its complete response, but cannot create or fill a newer buffer.
        if (periods[period.trackId] !== period) return existing?.takeIf { it.hasCompleteStream() }
        if (existing != null && existing.size > 0L) return existing
        // A partial unknown-length response has no safe byte ranges to resume from.
        return StreamBuffer(bufferPool).also { buffers.put(key, it) }
    }

    // A retry can fill missing ranges. A chunked response only has a known size after
    // the whole stream is in memory. Keep the pinned URL, offset and quality on reopen.
    @Synchronized
    internal fun reopenBufferedStream(trackId: String, baseMs: Long, allowPartial: Boolean = false): Boolean {
        val period = periods[trackId] ?: return false
        if (period.offsetSecs * 1_000L != baseMs) return false
        val pin = period.pin ?: return false
        val source = pin.source as? FfiPlaybackSource.StreamUrl ?: return false
        val buffer = buffers.get(BufferKey(source.url, pin.requiresSession)) ?: return false
        if (buffer.size <= 0L || (!allowPartial && !buffer.hasCompleteStream())) return false
        pendingPeriods[trackId] =
            PlaybackPeriod(trackId, generation, period.offsetSecs, period.profile, period.converted).also { it.pin = pin }
        return true
    }

    @Synchronized
    private fun isCurrentPeriod(trackId: String, period: PlaybackPeriod): Boolean =
        periods[trackId] === period

    /**
     * The next load of the song asks the server for another format, and every later play too if there
     * is [noDecoder] for it. False if the song already comes from there.
     */
    @Synchronized
    internal fun convert(trackId: String, noDecoder: Boolean): Boolean {
        val period = periods[trackId]?.takeUnless { it.converted } ?: return false
        if (noDecoder) withoutDecoder += trackId
        period.converted = true
        return true
    }

    /** Its saved copy plays here now. */
    @Synchronized
    internal fun copyReplaced(trackId: String) {
        withoutDecoder -= trackId
    }

    @Synchronized
    private fun hasNoDecoder(trackId: String): Boolean = trackId in withoutDecoder

    @Synchronized
    fun clearAllPinnedSources() {
        generation++
        withoutDecoder.clear()
        periods.clear()
        pendingPeriods.clear()
        buffers.evictAll()
        bufferPool = StreamBuffer.Pool()
    }

    @Synchronized
    fun isPinnedLocalFile(trackId: String): Boolean? =
        periods[trackId]?.pin?.let { it.source is FfiPlaybackSource.LocalFile }

    @Synchronized
    fun setTimeOffsetOverride(trackId: String, offsetSecs: Int) {
        if (trackId.isBlank()) return
        val active = periods.remove(trackId)
        val pending = pendingPeriods.remove(trackId)
        // Auto can switch to raw on Wi-Fi. Navidrome only honors timeOffset on a transcode.
        val profile = pending?.profile ?: active?.profile
        val converted = (pending ?: active)?.converted == true
        if (offsetSecs > 0 || profile != null || converted) {
            pendingPeriods[trackId] = PlaybackPeriod(trackId, generation, offsetSecs.coerceAtLeast(0), profile, converted)
        }
    }

    @Synchronized
    fun clearTimeOffsetOverride(trackId: String) {
        pendingPeriods.remove(trackId)
    }

    @Synchronized
    fun clearAllTimeOffsetOverrides() {
        pendingPeriods.clear()
    }

    override fun createDataSource(): DataSource =
        SoulbeetDataSource(
            context = appContext,
            coreProvider = coreProvider,
            qualityProfileProvider = qualityProfileProvider,
            httpDataSourceFactory = httpDataSourceFactory,
            authenticatedHttpDataSourceFactory = authenticatedHttpDataSourceFactory,
            periodFor = ::periodFor,
            bufferFor = ::bufferFor,
            isCurrentPeriod = ::isCurrentPeriod,
            hasNoDecoder = ::hasNoDecoder,
            onUnplayableCopy = onUnplayableCopy,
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
    private val bufferFor: (PlaybackPeriod, String, Boolean) -> StreamBuffer? = { _, _, _ -> null },
    private val isCurrentPeriod: (String, PlaybackPeriod) -> Boolean = { _, _ -> true },
    private val hasNoDecoder: (String) -> Boolean = { false },
    private val onUnplayableCopy: (String, FfiAudioQualityProfile) -> Unit = { _, _ -> },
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

    private fun awaitSession(read: suspend () -> List<FfiHttpHeader>): List<FfiHttpHeader> =
        try {
            runBlocking {
                withTimeoutOrNull(RESOLVE_SOURCE_TIMEOUT_MS) { read() }
            }
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            throw InterruptedIOException("Interrupted while checking playback session").apply { initCause(e) }
        } catch (e: Exception) {
            throw IOException("Could not check playback session", e)
        } ?: throw IOException("Timed out checking playback session")

    private fun currentSessionHeaders(core: CoreClient, url: String, dataSpec: DataSpec): List<FfiHttpHeader> {
        val headers = awaitSession { core.playbackSessionHeaders(url) }
        if (core.isOfflineOnly()) throw OfflineTrackUnavailableException("Offline mode enabled during seek")
        if (headers.isEmpty()) {
            throw StreamPolicyException("Playback session unavailable", dataSpec, PlaybackFailure.NO_SERVER)
        }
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
            val noDecoder = hasNoDecoder(trackId)
            val convert = noDecoder || period.converted
            period.converted = convert
            val resolved = try {
                runBlocking {
                    withTimeoutOrNull(RESOLVE_SOURCE_TIMEOUT_MS) {
                        val asked = period.profile ?: qualityProfileProvider()
                        val profile = if (convert) asked.converted() else asked
                        period.profile = profile
                        val found = core.resolvePlaybackSourceWithOffline(trackId, profile, offlineOnly)
                        // A saved copy goes first, also the original that cannot be played here.
                        val isOriginal = found is FfiPlaybackSource.LocalFile && found.format != profile.format
                        if (convert && isOriginal && !offlineOnly) {
                            core.resolveStreamSource(trackId, profile)
                                .also { if (noDecoder) onUnplayableCopy(trackId, profile) }
                        } else {
                            found
                        }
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
                val upstream = factory.createDataSource()
                if (headers.isNotEmpty() && upstream is SameOriginHttpDataSource && context is PlaybackSessionRecovery) {
                    fun current() = coreProvider() === core && isCurrentPeriod(trackId, period) && !core.isOfflineOnly()
                    upstream.recoverSession = { rejected ->
                        val previous = rejected.map { FfiHttpHeader(it.key, it.value) }
                        val restored = awaitSession {
                            if (current() && context.recoverPlaybackSession(core, source.url, previous) && current()) {
                                core.playbackSessionHeaders(source.url)
                            } else emptyList()
                        }
                        if (current()) restored.associate { it.name to it.value } else emptyMap()
                    }
                }
                val httpSource = AnswerCheckDataSource(upstream)
                for (header in headers) {
                    httpSource.setRequestProperty(header.name, header.value)
                }
                val spec = dataSpec.buildUpon()
                    .setUri(Uri.parse(source.url))
                    .build()
                val requiresSession = headers.isNotEmpty()
                val buffer = bufferFor(period, source.url, requiresSession)
                val delegate = if (buffer == null) httpSource else BufferedStreamDataSource(httpSource, buffer) {
                    // The prefix may have played for minutes before a missing range needs HTTP.
                    if (coreProvider() !== core || !isCurrentPeriod(trackId, period)) {
                        throw StreamPolicyException("Playback source changed", dataSpec)
                    }
                    if (core.isOfflineOnly()) throw OfflineTrackUnavailableException("Offline mode enabled during playback")
                    if (requiresSession) {
                        httpSource.clearAllRequestProperties()
                        for (header in currentSessionHeaders(core, source.url, dataSpec)) {
                            httpSource.setRequestProperty(header.name, header.value)
                        }
                    }
                }
                delegate to spec
            }
        }
    }

    companion object {
        private const val CORE_AWAIT_TIMEOUT_MS: Long = 5_000L
        private const val RESOLVE_SOURCE_TIMEOUT_MS: Long = 10_000L
    }
}

private val FfiAudioQualityProfile.format: String?
    get() = when (this) {
        is FfiAudioQualityProfile.CellularOpus160 -> "opus"
        is FfiAudioQualityProfile.CustomTranscode -> format
        is FfiAudioQualityProfile.LosslessFlac -> null
    }

/** Every Android device plays Opus and every Navidrome makes it. */
private fun FfiAudioQualityProfile.converted(): FfiAudioQualityProfile =
    if (this is FfiAudioQualityProfile.LosslessFlac) FfiAudioQualityProfile.CustomTranscode("opus", 320u) else this
