package org.soulbeet.media

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiPendingPin
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.corebindings.CoreClient

enum class PinDownloadPhase { QUEUED, DOWNLOADING, INCOMPLETE }

data class PinDownloadProgress(
    val completed: Int = 0,
    val total: Int = 0,
    val phase: PinDownloadPhase = PinDownloadPhase.DOWNLOADING,
    val storageLimitReached: Boolean = false,
) {
    val fraction: Float?
        get() = if (total > 0) (completed.toFloat() / total).coerceIn(0.08f, 1f) else null
}

/**
 * WorkManager owns transfers, including the first batch. SQLite owns intent and file
 * availability. This flow is only a projection for the current process's download buttons.
 */
object ManualPinDownloads {
    private const val PARALLEL_DOWNLOADS = 3
    private val pending = MutableStateFlow<Map<FfiPinTarget, PinDownloadProgress>>(emptyMap())
    val progress = pending.asStateFlow()
    private val stopped = MutableStateFlow<Set<FfiPinTarget>>(emptySet())
    private val serial = Mutex()
    private val saved = MutableSharedFlow<List<String>>()
    val savedTracks = saved.asSharedFlow()

    fun queue(target: FfiPinTarget, missing: Int) {
        pending.update { it + (target to PinDownloadProgress(0, missing, PinDownloadPhase.QUEUED)) }
    }

    fun markIncomplete(target: FfiPinTarget) {
        pending.update { current ->
            val item = current[target] ?: return@update current
            current + (target to item.copy(phase = PinDownloadPhase.INCOMPLETE))
        }
    }

    fun forget(target: FfiPinTarget) {
        pending.update { it - target }
    }

    fun clear() {
        pending.value = emptyMap()
    }

    /**
     * Ends the download of music that is already kept, the songs that are here stay. False for a
     * first download, which is given up as a whole.
     */
    suspend fun stop(core: CoreClient, target: FfiPinTarget): Boolean {
        if (!core.stopPinDownload(target)) return false
        stopped.update { it + target }
        pendingTracks(core, target)?.let { if (it.missing.isEmpty()) forget(target) else rest(target, it) }
        return true
    }

    // A lost folder is neither an empty work list nor permission to download a
    // second copy. Leave that pin incomplete and continue with other collections.
    private suspend fun pendingTracks(core: CoreClient, target: FfiPinTarget): FfiPendingPin? = try {
        core.pendingManualPinTracks(target)
    } catch (_: FfiException.Offline) {
        pending.update { current ->
            val item = current[target] ?: PinDownloadProgress()
            current + (target to item.copy(phase = PinDownloadPhase.INCOMPLETE, storageLimitReached = false))
        }
        null
    }

    /** What is said of a collection while nothing of it is loading. */
    private fun rest(target: FfiPinTarget, open: FfiPendingPin) = pending.update { current ->
        val full = open.incomplete && current[target]?.storageLimitReached == true
        val phase = if (open.incomplete) PinDownloadPhase.INCOMPLETE else PinDownloadPhase.QUEUED
        current + (target to PinDownloadProgress(0, open.missing.size, phase, full))
    }

    /** Says of each kept collection whether songs are missing, also when work cannot start now. */
    suspend fun restore(core: CoreClient): Boolean {
        var hasDue = false
        for (pin in core.listPinnedTargets()) {
            val open = pendingTracks(core, pin.target) ?: continue
            hasDue = hasDue || open.due.isNotEmpty()
            val shown = pending.value[pin.target]?.phase
            when {
                // The worker says when a running download ends.
                shown == PinDownloadPhase.DOWNLOADING -> Unit
                open.missing.isEmpty() -> forget(pin.target)
                else -> rest(pin.target, open)
            }
        }
        return hasDue
    }

    /** Returns true when songs came in meanwhile. Never re-pin a target from a work request. */
    internal suspend fun reconcile(
        core: CoreClient,
        canRetry: Boolean,
        quality: () -> FfiAudioQualityProfile,
    ): Boolean = serial.withLock {
        var retry = false
        var storageFull = false
        var away = false
        for (pin in core.listPinnedTargets()) {
            if (away) break
            currentCoroutineContext().ensureActive()
            val target = pin.target
            stopped.update { it - target }
            val open = pendingTracks(core, target) ?: continue
            if (open.missing.isEmpty()) {
                forget(target)
                continue
            }

            var completed = 0
            fun publish(phase: PinDownloadPhase) {
                pending.update { it + (target to PinDownloadProgress(completed, open.missing.size, phase, storageFull)) }
            }

            if (storageFull) {
                publish(PinDownloadPhase.INCOMPLETE)
                continue
            }
            if (core.isOfflineOnly() || open.due.isEmpty()) {
                rest(target, open)
                continue
            }
            // A try the listener did not ask for leaves the sign of an incomplete copy alone.
            val running = if (open.incomplete) PinDownloadPhase.INCOMPLETE else PinDownloadPhase.DOWNLOADING
            publish(running)
            try {
                for (batch in open.due.chunked(PARALLEL_DOWNLOADS)) {
                    currentCoroutineContext().ensureActive()
                    if (core.isOfflineOnly() || core.listPinnedTargets().none { it.target == target }) break
                    val profile = quality()
                    val errors = coroutineScope {
                        batch.map { id ->
                            async {
                                try {
                                    // The collection owns the pin. A separate track pin would
                                    // survive removing the collection during this download.
                                    core.downloadTrack(id, profile, pinned = false, pinSource = null)
                                    null
                                } catch (e: FfiException) {
                                    e
                                }
                            }
                        }.awaitAll()
                    }
                    val downloaded = batch.filterIndexed { index, _ -> errors[index] == null }
                    if (downloaded.isNotEmpty()) saved.emit(downloaded)
                    completed += downloaded.size
                    if (errors.any { it is FfiException.AudioStorageFull }) {
                        storageFull = true
                        break
                    }
                    if (target in stopped.value) break
                    // A song that failed and is due all the same got no answer. The others would get none.
                    val failed = batch - downloaded.toSet()
                    away = failed.isNotEmpty() && pendingTracks(core, target)?.due.orEmpty().any { it in failed }
                    if (away) break
                    publish(running)
                }
                // Files may have been removed, membership changed or the pin cancelled mid-transfer.
                val left = pendingTracks(core, target) ?: continue
                when {
                    left.missing.isEmpty() -> forget(target)
                    storageFull -> publish(PinDownloadPhase.INCOMPLETE)
                    else -> {
                        // Without an answer the core says when to ask again, and the next sync does.
                        retry = retry || (canRetry && !away && !core.isOfflineOnly() && left.due.isNotEmpty())
                        rest(target, left)
                    }
                }
            } catch (e: CancellationException) {
                rest(target, open)
                throw e
            } catch (e: Exception) {
                publish(PinDownloadPhase.INCOMPLETE)
                throw e
            }
        }
        retry && !storageFull
    }
}
