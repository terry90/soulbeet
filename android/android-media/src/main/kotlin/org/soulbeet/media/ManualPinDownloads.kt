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
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiException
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
    val pausedForStorage: Boolean get() = pending.value.values.any { it.storageLimitReached }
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

    // A lost folder is neither an empty work list nor permission to download a
    // second copy. Leave that pin incomplete and continue with other collections.
    private suspend fun pendingTracks(core: CoreClient, target: FfiPinTarget): List<String>? = try {
        core.pendingManualPinTracks(target)
    } catch (_: FfiException.Offline) {
        pending.update { current ->
            val item = current[target] ?: PinDownloadProgress()
            current + (target to item.copy(phase = PinDownloadPhase.INCOMPLETE, storageLimitReached = false))
        }
        null
    }

    /** Restore queued indicators even when offline and network-constrained work cannot start. */
    suspend fun restore(core: CoreClient): Boolean {
        var hasPending = false
        for (pin in core.listPinnedTargets()) {
            val missing = pendingTracks(core, pin.target) ?: continue
            if (missing.isEmpty()) {
                if (pending.value[pin.target]?.phase == PinDownloadPhase.INCOMPLETE) forget(pin.target)
            } else {
                hasPending = true
                pending.update { current ->
                    val existing = current[pin.target]
                    if (existing != null && existing.phase != PinDownloadPhase.INCOMPLETE) current
                    else current + (pin.target to PinDownloadProgress(0, missing.size, PinDownloadPhase.QUEUED))
                }
            }
        }
        return hasPending
    }

    /** Returns true only for retryable failures. Never re-pin a target from a work request. */
    internal suspend fun reconcile(
        core: CoreClient,
        canRetry: Boolean,
        quality: () -> FfiAudioQualityProfile,
    ): Boolean {
        var retry = false
        var storageFull = false
        for (pin in core.listPinnedTargets()) {
            currentCoroutineContext().ensureActive()
            val target = pin.target
            val missing = pendingTracks(core, target) ?: continue
            if (missing.isEmpty()) {
                forget(target)
                continue
            }
            if (core.isOfflineOnly()) {
                queue(target, missing.size)
                continue
            }

            var completed = 0
            var transient = false
            fun publish(phase: PinDownloadPhase) {
                pending.update { it + (target to PinDownloadProgress(completed, missing.size, phase, storageFull)) }
            }

            if (storageFull) {
                publish(PinDownloadPhase.INCOMPLETE)
                continue
            }
            publish(PinDownloadPhase.DOWNLOADING)
            try {
                for (batch in missing.chunked(PARALLEL_DOWNLOADS)) {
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
                    transient = transient || errors.any { it != null && OfflineSyncWorker.isRetryableError(it) }
                    publish(PinDownloadPhase.DOWNLOADING)
                }
                // Files may have been removed, membership changed or the pin cancelled mid-transfer.
                val remaining = pendingTracks(core, target) ?: continue
                when {
                    remaining.isEmpty() -> forget(target)
                    core.isOfflineOnly() -> queue(target, remaining.size)
                    storageFull -> publish(PinDownloadPhase.INCOMPLETE)
                    canRetry && (transient || completed == missing.size) -> {
                        retry = true
                        queue(target, remaining.size)
                    }
                    else -> publish(PinDownloadPhase.INCOMPLETE)
                }
            } catch (e: CancellationException) {
                publish(PinDownloadPhase.QUEUED)
                throw e
            } catch (e: Exception) {
                publish(PinDownloadPhase.INCOMPLETE)
                throw e
            }
        }
        return retry && !storageFull
    }
}
