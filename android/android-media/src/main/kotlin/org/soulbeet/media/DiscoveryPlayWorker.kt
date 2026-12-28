package org.soulbeet.media

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider

/** Preview retries never hold up a curation edit or a new listen. */
class DiscoveryPlayWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val core = SoulbeetCoreProvider.awaitOrNull()
            ?: return if (SoulbeetCoreProvider.isExplicitlyUnconfigured()) Result.success() else Result.retry()
        return try {
            drain(applicationContext, core)
            Result.success()
        } catch (e: CancellationException) {
            throw e
        } catch (_: SessionSignInRequired) {
            return Result.success()
        } catch (_: Exception) {
            Result.retry()
        }
    }

    companion object {
        const val TAG = "soulbeet_discovery_plays"
        private val recovery = CoroutineScope(SupervisorJob() + Dispatchers.IO)

        // Recover an interrupted enqueue on startup and reconnect without scheduling empty work.
        fun recover(context: Context, core: CoreClient) {
            val app = context.applicationContext
            recovery.launch { runCatching { drain(app, core) } }
        }

        private suspend fun drain(context: Context, core: CoreClient) {
            if (core.isOfflineOnly()) return
            core.drainDiscoveryPlays()?.let { deadline -> schedule(context, deadline) }
        }

        internal fun schedule(context: Context, deadline: Long? = null) {
            val request = OneTimeWorkRequestBuilder<DiscoveryPlayWorker>()
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .addTag(TAG)
            val manager = WorkManager.getInstance(context)
            val now = System.currentTimeMillis() / 1_000L
            if (deadline == null || deadline <= now) {
                manager.enqueueUniqueWork(TAG, ExistingWorkPolicy.APPEND_OR_REPLACE, request.build())
            } else {
                request.setInitialDelay(deadline - now, TimeUnit.SECONDS)
                manager.enqueueUniqueWork("${TAG}_$deadline", ExistingWorkPolicy.KEEP, request.build())
            }
        }
    }
}
