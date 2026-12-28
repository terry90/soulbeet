package org.soulbeet.app.data

import android.content.Context
import androidx.work.CoroutineWorker
import androidx.work.ListenableWorker
import androidx.work.WorkerParameters
import kotlinx.coroutines.CancellationException
import org.soulbeet.app.SoulbeetApplication
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SessionSignInRequired
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.time.Instant
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.ZoneOffset

/**
 * Periodic [CoroutineWorker] checking unread household share notifications while the app is idle.
 *
 * - Skips cleanly when signed out, Offline Only, or Share Notifications are disabled.
 * - Seeds the first-run baseline silently so initial installs never buzz with old shares.
 * - Reconciles active OS notifications against current unread IDs so shares read on Web clear.
 * - When the app is in the foreground, bumps the in-app refresh trigger instead of buzzing.
 * - When backgrounded with multiple new unread shares, posts individual child notifications
 *   (alerting at most once) and updates the InboxStyle group summary across active shares.
 */
class ShareNotificationCheckWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {

    override suspend fun doWork(): Result {
        val soulbeetApp = applicationContext as? SoulbeetApplication
        val prefsStore = soulbeetApp?.preferencesStore ?: AppPreferencesStore(applicationContext)
        val stateStore = soulbeetApp?.shareNotificationStateStore
            ?: ShareNotificationStateStore(applicationContext)

        return executeShareNotificationPoll(
            runAttemptCount = runAttemptCount,
            configProvider = { prefsStore.getSnapshot() },
            stateStore = stateStore,
            coreAwaitProvider = { SoulbeetCoreProvider.awaitOrNull() },
            coreGetProvider = { SoulbeetCoreProvider.getOrNull() },
            isExplicitlyUnconfiguredProvider = { SoulbeetCoreProvider.isExplicitlyUnconfigured() },
            isAppInForegroundProvider = { SoulbeetApplication.isAppInForeground.value },
            onNotifyInAppChanged = { soulbeetApp?.connectController?.notifyNotificationsChanged() },
            reconcileActiveNotifications = { unreadIds ->
                ShareNotificationManager.reconcileActiveNotifications(applicationContext, unreadIds)
            },
            cancelAllNotifications = {
                ShareNotificationManager.cancelAllShareNotifications(applicationContext)
            },
            postSingleShare = { notificationId, batchId, title, body, silent ->
                ShareNotificationManager.postSingleShare(
                    context = applicationContext,
                    notificationId = notificationId,
                    batchId = batchId,
                    title = title,
                    body = body,
                    silent = silent,
                )
            },
            postBurstChildShare = { notificationId, batchId, title, body, silent ->
                ShareNotificationManager.postSingleShare(
                    context = applicationContext,
                    notificationId = notificationId,
                    batchId = batchId,
                    title = title,
                    body = body,
                    silent = silent,
                    updateGroupSummary = false,
                )
            },
            postSummaryNotification = { count, lines, silent ->
                ShareNotificationManager.refreshGroupSummary(
                    context = applicationContext,
                    fallbackCount = count,
                    fallbackLines = lines,
                    silent = silent,
                )
            },
        )
    }

    companion object {
        internal const val MAX_RETRY_ATTEMPTS: Int = 3
        internal const val POLL_LIMIT: UInt = 20u

        /**
         * Mirrors `OfflineSyncWorker.isRetryableError`: retries only transient network/server
         * errors and never loops on permanent 4xx client/auth errors.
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

        internal fun isPermanentSkipError(error: FfiException): Boolean =
            when (error) {
                is FfiException.NotConfigured,
                is FfiException.Offline -> true

                is FfiException.ServerHttp -> {
                    val status = error.status.toInt()
                    status == 401 || status == 403 || status == 404
                }

                else -> false
            }
    }
}

internal suspend fun executeShareNotificationPoll(
    runAttemptCount: Int,
    configProvider: suspend () -> PersistedAppConfig,
    stateStore: ShareNotificationStateStore,
    coreAwaitProvider: suspend () -> CoreClient?,
    coreGetProvider: () -> CoreClient?,
    isExplicitlyUnconfiguredProvider: () -> Boolean,
    isAppInForegroundProvider: () -> Boolean,
    onNotifyInAppChanged: () -> Unit,
    reconcileActiveNotifications: (Set<String>) -> Unit,
    cancelAllNotifications: () -> Unit,
    postSingleShare: (
        notificationId: String,
        batchId: String,
        title: String,
        body: String,
        silent: Boolean,
    ) -> Boolean,
    postBurstChildShare: (
        notificationId: String,
        batchId: String,
        title: String,
        body: String,
        silent: Boolean,
    ) -> Boolean = postSingleShare,
    postSummaryNotification: (
        count: Int,
        lines: List<String>,
        silent: Boolean,
    ) -> Boolean,
): ListenableWorker.Result {
    if (isExplicitlyUnconfiguredProvider()) {
        return ListenableWorker.Result.success()
    }

    val cfg = configProvider()
    if (!cfg.isConfigured || cfg.offlineOnly) {
        return ListenableWorker.Result.success()
    }
    if (!stateStore.isNotificationsEnabled()) {
        return ListenableWorker.Result.success()
    }

    val core = coreAwaitProvider()
    if (core == null) {
        if (isExplicitlyUnconfiguredProvider()) {
            return ListenableWorker.Result.success()
        }
        return if (runAttemptCount < ShareNotificationCheckWorker.MAX_RETRY_ATTEMPTS) {
            ListenableWorker.Result.retry()
        } else {
            ListenableWorker.Result.failure()
        }
    }
    if (core.isOfflineOnly()) {
        return ListenableWorker.Result.success()
    }

    val expectedScope = ShareNotificationStateStore.scopeKey(cfg.serverUrl, cfg.username)
    val accountSwitched = stateStore.ensureAccountScope(cfg.serverUrl, cfg.username)
    if (accountSwitched) {
        cancelAllNotifications()
    }

    val page = try {
        core.listNotifications(
            limit = ShareNotificationCheckWorker.POLL_LIMIT,
            offset = 0u,
            unreadOnly = true,
        )
    } catch (ce: CancellationException) {
        throw ce
    } catch (_: SessionSignInRequired) {
        return ListenableWorker.Result.success()
    } catch (e: FfiException) {
        return when {
            ShareNotificationCheckWorker.isPermanentSkipError(e) -> ListenableWorker.Result.success()
            ShareNotificationCheckWorker.isRetryableError(e) &&
                runAttemptCount < ShareNotificationCheckWorker.MAX_RETRY_ATTEMPTS -> ListenableWorker.Result.retry()
            else -> ListenableWorker.Result.success()
        }
    } catch (_: Exception) {
        return if (runAttemptCount < ShareNotificationCheckWorker.MAX_RETRY_ATTEMPTS) {
            ListenableWorker.Result.retry()
        } else {
            ListenableWorker.Result.failure()
        }
    }

    // Mid-poll sign-out, account-switch, or offline race guard before mutating OS notification shade.
    val activeCore = coreGetProvider()
    if (activeCore !== core ||
        isExplicitlyUnconfiguredProvider() ||
        activeCore.isOfflineOnly() ||
        stateStore.getSnapshot().accountScopeKey != expectedScope
    ) {
        return ListenableWorker.Result.success()
    }

    val currentUnreadIds = page.items
        .map { it.id.trim() }
        .filter { it.isNotEmpty() }
        .toSet()
    if (ShareNotificationManager.shouldReconcileUnreadPage(
            unreadCount = page.unreadCount,
            fetchedUnreadCount = currentUnreadIds.size,
            unreadOnly = true,
            nextCursor = page.nextCursor,
        )
    ) {
        reconcileActiveNotifications(currentUnreadIds)
    }

    val shareItems = page.items.filter { item ->
        item.id.isNotBlank() && !item.sharePayload?.batchId.isNullOrBlank()
    }
    val cachedPayloads = shareItems.mapNotNull { it.toCachedSharePayload() }
    if (cachedPayloads.isNotEmpty()) {
        stateStore.cachePayloads(cachedPayloads)
    }

    val maxCreatedAtEpochSec = shareItems
        .mapNotNull { parseNotificationEpochSec(it.createdAt) }
        .maxOrNull()
        ?: 0L

    val stateSnapshot = stateStore.getSnapshot()
    if (!stateSnapshot.baselineInitialized) {
        val baselineEntries = LinkedHashMap<String, String>()
        for (item in shareItems) {
            val batchId = item.sharePayload?.batchId?.trim().orEmpty()
            if (batchId.isNotEmpty()) {
                baselineEntries[item.id.trim()] = batchId
            }
        }
        stateStore.markBaselineInitialized(
            entries = baselineEntries,
            lastCreatedAtEpochSec = maxCreatedAtEpochSec,
        )
        if (isAppInForegroundProvider()) {
            onNotifyInAppChanged()
        }
        return ListenableWorker.Result.success()
    }

    if (isAppInForegroundProvider()) {
        val pairs = shareItems.mapNotNull { item ->
            val batchId = item.sharePayload?.batchId?.trim().orEmpty()
            if (batchId.isNotEmpty()) item.id.trim() to batchId else null
        }
        if (pairs.isNotEmpty()) {
            stateStore.recordBatchIfNew(pairs, maxCreatedAtEpochSec)
        }
        onNotifyInAppChanged()
        return ListenableWorker.Result.success()
    }

    val entryPairs = shareItems.mapNotNull { item ->
        val batchId = item.sharePayload?.batchId?.trim().orEmpty()
        if (batchId.isNotEmpty()) item.id.trim() to batchId else null
    }
    val newlyRecordedIds = stateStore.recordBatchIfNew(entryPairs, maxCreatedAtEpochSec)
        .map { it.first }
        .toSet()

    if (newlyRecordedIds.isEmpty()) {
        return ListenableWorker.Result.success()
    }

    // Final re-check immediately before posting OS notifications.
    val finalCore = coreGetProvider()
    if (finalCore !== core ||
        isExplicitlyUnconfiguredProvider() ||
        finalCore.isOfflineOnly() ||
        stateStore.getSnapshot().accountScopeKey != expectedScope ||
        !stateStore.isNotificationsEnabled()
    ) {
        return ListenableWorker.Result.success()
    }

    val newItems = shareItems.filter { it.id.trim() in newlyRecordedIds }
    if (newItems.size == 1) {
        val item = newItems.first()
        val batchId = item.sharePayload?.batchId?.trim().orEmpty()
        if (batchId.isNotEmpty()) {
            val silent = stateStore.shouldSilenceBurstAndRecordAlert()
            postSingleShare(item.id.trim(), batchId, item.title, item.body, silent)
        }
    } else if (newItems.size > 1) {
        val burstSilent = stateStore.shouldSilenceBurstAndRecordAlert()
        var postedAny = false
        newItems.forEachIndexed { index, item ->
            val batchId = item.sharePayload?.batchId?.trim().orEmpty()
            if (batchId.isNotEmpty()) {
                val childSilent = if (index == 0) burstSilent else true
                if (postBurstChildShare(item.id.trim(), batchId, item.title, item.body, childSilent)) {
                    postedAny = true
                }
            }
        }
        if (postedAny) {
            val lines = newItems.map { item ->
                ShareNotificationManager.formatSummaryLine(item.title, item.body)
            }
            postSummaryNotification(newItems.size, lines, true)
        }
    }

    return ListenableWorker.Result.success()
}

internal fun FfiUserNotification.toCachedSharePayload(): CachedShareNotificationPayload? {
    val payload = sharePayload ?: return null
    val cleanBatchId = payload.batchId.trim()
    if (cleanBatchId.isEmpty()) return null
    return CachedShareNotificationPayload(
        batchId = cleanBatchId,
        title = title,
        body = body,
        senderUsername = payload.senderUsername,
        leadSongId = payload.leadSongId?.trim()?.takeIf { it.isNotEmpty() },
        leadTitle = payload.leadTitle.trim().takeIf { it.isNotEmpty() },
        leadArtist = payload.leadArtist.trim().takeIf { it.isNotEmpty() },
        leadAlbum = payload.leadAlbum.trim().takeIf { it.isNotEmpty() },
    )
}

internal fun parseNotificationEpochSec(raw: String): Long? {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return null
    val normalized = trimmed.replace(' ', 'T')
    val instant = runCatching { OffsetDateTime.parse(trimmed).toInstant() }.getOrNull()
        ?: runCatching { OffsetDateTime.parse(normalized).toInstant() }.getOrNull()
        ?: runCatching { Instant.parse(trimmed) }.getOrNull()
        ?: runCatching { LocalDateTime.parse(normalized).toInstant(ZoneOffset.UTC) }.getOrNull()
        ?: return null
    return instant.epochSecond
}
