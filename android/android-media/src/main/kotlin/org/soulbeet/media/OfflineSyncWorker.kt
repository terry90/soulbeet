package org.soulbeet.media

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.Data
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import kotlinx.coroutines.CancellationException
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiCachePolicy
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.util.concurrent.TimeUnit

/** No amount of worker retries can restore a revoked session. Leave queued changes in place. */
class SessionSignInRequired : java.io.IOException("Sign in required")

/** The application owns the saved session shared by the player and the sync worker. */
interface SessionMaintenance {
    suspend fun prepareSession(core: CoreClient)
}

/**
 * Background [CoroutineWorker] synchronizing `lib/client-core`'s local SQLite mirror, draining the
 * offline curation/scrobble outbox, and executing Wi-Fi auto-cache pinning rules.
 */
class OfflineSyncWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {

    override suspend fun doWork(): Result {
        val core = SoulbeetCoreProvider.awaitOrNull()
        if (core == null) {
            if (SoulbeetCoreProvider.isExplicitlyUnconfigured()) {
                return Result.success()
            }
            return if (runAttemptCount < MAX_RETRY_ATTEMPTS) Result.retry() else Result.failure()
        }
        if (core.isOfflineOnly()) {
            return Result.success()
        }

        val drainOutbox = inputData.getBoolean(KEY_DRAIN_OUTBOX, true)
        val runSync = inputData.getBoolean(KEY_RUN_SYNC, true)
        val forceFullSync = inputData.getBoolean(KEY_FORCE_FULL_SYNC, false)
        val runAutoCache = inputData.getBoolean(KEY_RUN_AUTO_CACHE, false)

        return try {
            if (runAutoCache && !canAutoDownload(core.cachePolicy(), isUnmeteredConnection(applicationContext))) {
                return Result.success()
            }
            (applicationContext as? SessionMaintenance)?.prepareSession(core)
            if (core.isOfflineOnly()) return Result.success()
            if (runSync) DiscoveryPlayWorker.recover(applicationContext, core)
            if (drainOutbox) {
                SoulbeetWorkScheduler.drainOutbox(applicationContext, core)
            }
            if (runSync) {
                SoulbeetWorkScheduler.syncLibrary(applicationContext, core, forceFullSync)
                SoulbeetMediaRepository.shared.notifyMixesSynced()
                if (!core.isOfflineOnly()) {
                    try {
                        core.warmCoverArtCache(maxItems = 60u, size = 512u)
                    } catch (e: CancellationException) {
                        throw e
                    } catch (_: Exception) {
                        // Best-effort cover art warming; never fail background sync.
                    }
                }
            }
            if (inputData.getBoolean(KEY_MANUAL_PINS, false)) {
                val retry = ManualPinDownloads.reconcile(core, runAttemptCount < MAX_RETRY_ATTEMPTS) {
                    parseQualityProfile(
                        SoulbeetMediaRepository.shared.playbackState.value.qualityProfileKey,
                        isUnmeteredConnection(applicationContext),
                    )
                }
                SoulbeetMediaRepository.shared.notifyMixesSynced()
                core.nextPinRetryAt()?.let { SoulbeetWorkScheduler.enqueueManualPins(applicationContext, at = it) }
                if (retry) return Result.retry()
            }
            if (runAutoCache && !core.isOfflineOnly()) {
                // Sync can outlast the network or quality choice that started the worker.
                val unmetered = isUnmeteredConnection(applicationContext)
                val profile = parseQualityProfile(
                    SoulbeetMediaRepository.shared.playbackState.value.qualityProfileKey,
                    unmetered,
                )
                core.runAutoCacheRules(profile = profile, isWifi = unmetered)
            }
            Result.success()
        } catch (e: CancellationException) {
            throw e
        } catch (_: SessionSignInRequired) {
            Result.success()
        } catch (e: FfiException) {
            if (isRetryableError(e) && runAttemptCount < MAX_RETRY_ATTEMPTS) {
                Result.retry()
            } else {
                Result.failure()
            }
        } catch (_: Exception) {
            if (runAttemptCount < MAX_RETRY_ATTEMPTS) {
                Result.retry()
            } else {
                Result.failure()
            }
        }
    }

    companion object {
        const val KEY_DRAIN_OUTBOX: String = "drain_outbox"
        const val KEY_RUN_SYNC: String = "run_sync"
        const val KEY_FORCE_FULL_SYNC: String = "force_full_sync"
        const val KEY_MANUAL_PINS: String = "manual_pins"
        const val KEY_RUN_AUTO_CACHE: String = "run_auto_cache"

        const val PROFILE_AUTO: String = "auto"
        const val PROFILE_LOSSLESS_FLAC: String = "lossless_flac"
        const val PROFILE_CELLULAR_OPUS_160: String = "cellular_opus_160"

        internal const val MAX_RETRY_ATTEMPTS: Int = 5

        internal fun canAutoDownload(policy: FfiCachePolicy, unmetered: Boolean): Boolean =
            (!policy.wifiOnlyAutoCache || unmetered) &&
                (policy.autoPinDriveMix || policy.autoPinStarred || policy.autoPinWeeklyRadar || policy.autoPinActiveSeasonal)

        /**
         * Returns `true` only for transient network/server errors. Permanent client HTTP errors
         * (400/401/403/404) are NOT retried to avoid futile battery-draining loops.
         */
        internal fun isRetryableError(error: FfiException): Boolean =
            when (error) {
                is FfiException.Http,
                is FfiException.WebSocket,
                is FfiException.Io -> true

                is FfiException.ServerHttp -> {
                    val status = error.status.toInt()
                    status == 408 || status == 429 || status >= 500
                }

                else -> false
            }

        internal fun parseQualityProfile(
            raw: String?,
            isUnmetered: Boolean = false,
        ): FfiAudioQualityProfile = resolveEffectiveAudioQuality(raw, isUnmetered)

        fun isUnmeteredConnection(context: Context): Boolean {
            val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                ?: return false
            val activeNetwork = cm.activeNetwork ?: return false
            val caps = cm.getNetworkCapabilities(activeNetwork) ?: return false
            return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        }
    }
}

/**
 * Convenience scheduler for periodic library sync, Wi-Fi auto-cache rules, and immediate outbox
 * drain after offline curation or scrobble mutations.
 */
object SoulbeetWorkScheduler {

    const val WORK_MANUAL_PINS: String = "soulbeet_manual_pins"
    const val TAG_PIN_RETRY: String = "soulbeet_pin_retry"
    const val TAG_OUTBOX_RETRY: String = "soulbeet_outbox_retry"
    const val WORK_PERIODIC_SYNC: String = "soulbeet_periodic_sync"
    const val WORK_PERIODIC_AUTO_CACHE: String = "soulbeet_periodic_auto_cache"
    const val WORK_IMMEDIATE_OUTBOX_DRAIN: String = "soulbeet_immediate_outbox_drain"

    /**
     * Schedules periodic library sync + outbox drain on any connected network, and periodic
     * auto-cache downloads constrained to [NetworkType.UNMETERED] (Wi-Fi) by default.
     */
    fun schedulePeriodicSync(
        context: Context,
        syncIntervalHours: Long = 6L,
        autoCacheIntervalHours: Long = 12L,
        wifiOnlyAutoCache: Boolean = true,
    ) {
        val workManager = WorkManager.getInstance(context)

        val syncConstraints = Constraints.Builder()
            .setRequiredNetworkType(NetworkType.CONNECTED)
            .build()

        val syncInput = Data.Builder()
            .putBoolean(OfflineSyncWorker.KEY_DRAIN_OUTBOX, true)
            .putBoolean(OfflineSyncWorker.KEY_RUN_SYNC, true)
            .putBoolean(OfflineSyncWorker.KEY_RUN_AUTO_CACHE, false)
            .build()

        val syncRequest = PeriodicWorkRequestBuilder<OfflineSyncWorker>(
            syncIntervalHours.coerceAtLeast(1L),
            TimeUnit.HOURS,
        )
            .setConstraints(syncConstraints)
            .setInputData(syncInput)
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30L, TimeUnit.SECONDS)
            .build()

        workManager.enqueueUniquePeriodicWork(
            WORK_PERIODIC_SYNC,
            ExistingPeriodicWorkPolicy.UPDATE,
            syncRequest,
        )

        val cacheNetworkType = if (wifiOnlyAutoCache) {
            NetworkType.UNMETERED
        } else {
            NetworkType.CONNECTED
        }
        val cacheConstraints = Constraints.Builder()
            .setRequiredNetworkType(cacheNetworkType)
            .setRequiresBatteryNotLow(true)
            .build()

        val cacheInput = Data.Builder()
            .putBoolean(OfflineSyncWorker.KEY_DRAIN_OUTBOX, true)
            .putBoolean(OfflineSyncWorker.KEY_RUN_SYNC, true)
            .putBoolean(OfflineSyncWorker.KEY_RUN_AUTO_CACHE, true)
            .build()

        val cacheRequest = PeriodicWorkRequestBuilder<OfflineSyncWorker>(
            autoCacheIntervalHours.coerceAtLeast(1L),
            TimeUnit.HOURS,
        )
            .setConstraints(cacheConstraints)
            .setInputData(cacheInput)
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 1L, TimeUnit.MINUTES)
            .build()

        workManager.enqueueUniquePeriodicWork(
            WORK_PERIODIC_AUTO_CACHE,
            ExistingPeriodicWorkPolicy.UPDATE,
            cacheRequest,
        )
    }

    /**
     * User-requested transfers use any connected network, with the selected quality
     * re-evaluated for each batch. Automatic rules remain separately constrained. With [at],
     * in seconds since 1970, the songs that failed are asked for again then.
     */
    fun enqueueManualPins(context: Context, onlyIfIdle: Boolean = false, at: Long? = null) {
        val request = OneTimeWorkRequestBuilder<OfflineSyncWorker>()
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .setInputData(
                Data.Builder()
                    .putBoolean(OfflineSyncWorker.KEY_DRAIN_OUTBOX, false)
                    .putBoolean(OfflineSyncWorker.KEY_RUN_SYNC, false)
                    .putBoolean(OfflineSyncWorker.KEY_MANUAL_PINS, true)
                    .build(),
            )
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 15L, TimeUnit.SECONDS)
        if (at != null) request.setInitialDelay(secondsUntil(at), TimeUnit.SECONDS).addTag(TAG_PIN_RETRY)
        WorkManager.getInstance(context).enqueueUniqueWork(
            if (at == null) WORK_MANUAL_PINS else "${TAG_PIN_RETRY}_$at",
            if (onlyIfIdle || at != null) ExistingWorkPolicy.KEEP else ExistingWorkPolicy.APPEND_OR_REPLACE,
            request.build(),
        )
    }

    private fun secondsUntil(at: Long): Long = (at - System.currentTimeMillis() / 1000L).coerceAtLeast(0L)

    suspend fun syncLibrary(context: Context, core: CoreClient, forceFull: Boolean = false): FfiSyncReport =
        syncAndSchedulePins(core, forceFull) { enqueueManualPins(context) }

    // Both foreground and background sync can change playlist membership or audio.
    // Append a check even if a worker is already processing the pre-sync list.
    internal suspend fun syncAndSchedulePins(
        core: CoreClient,
        forceFull: Boolean,
        schedule: () -> Unit,
    ): FfiSyncReport = core.syncNow(forceFull).also {
        if (ManualPinDownloads.restore(core) && !core.isOfflineOnly()) schedule()
        // It only succeeds with a music server, which can have been connected on another device.
        SoulbeetMediaRepository.shared.forgetFailure(PlaybackFailure.NO_SERVER)
    }

    suspend fun drainOutbox(context: Context, core: CoreClient): FfiDrainReport =
        drainAndSchedule(core) { deadline -> enqueueOutboxDrain(context, deadline) }

    internal suspend fun drainAndSchedule(core: CoreClient, schedule: (Long) -> Unit): FfiDrainReport =
        core.drainOutbox().also { it.nextRetryAt?.let(schedule) }

    /**
     * Enqueues a one-time [NetworkType.CONNECTED] job to drain pending outbox mutations as soon as
     * connectivity is available. Uses [ExistingWorkPolicy.APPEND_OR_REPLACE] so rapid mutations
     * never cancel an in-flight drain.
     */
    fun enqueueImmediateOutboxDrain(context: Context) = enqueueOutboxDrain(context, null)

    private fun enqueueOutboxDrain(context: Context, deadline: Long?) {
        val constraints = Constraints.Builder()
            .setRequiredNetworkType(NetworkType.CONNECTED)
            .build()

        val input = Data.Builder()
            .putBoolean(OfflineSyncWorker.KEY_DRAIN_OUTBOX, true)
            .putBoolean(OfflineSyncWorker.KEY_RUN_SYNC, false)
            .putBoolean(OfflineSyncWorker.KEY_RUN_AUTO_CACHE, false)
            .build()

        val request = OneTimeWorkRequestBuilder<OfflineSyncWorker>()
            .setConstraints(constraints)
            .setInputData(input)
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 15L, TimeUnit.SECONDS)

        // Keep future deadlines off the immediate chain: a new edit for a different
        // song must never wait behind another song's retry. Coalesce identical wakeups.
        if (deadline != null) {
            request.setInitialDelay(secondsUntil(deadline), TimeUnit.SECONDS).addTag(TAG_OUTBOX_RETRY)
        }
        WorkManager.getInstance(context).enqueueUniqueWork(
            if (deadline == null) WORK_IMMEDIATE_OUTBOX_DRAIN else "${TAG_OUTBOX_RETRY}_$deadline",
            if (deadline == null) ExistingWorkPolicy.APPEND_OR_REPLACE else ExistingWorkPolicy.KEEP,
            request.build(),
        )
    }
}
