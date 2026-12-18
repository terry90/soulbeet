package org.soulbeet.app.data

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.soulbeet.app.MainActivity
import org.soulbeet.app.R
import org.soulbeet.media.LocalizedContext

/**
 * Manages local Android OS notifications for incoming household music shares (`soulbeet_shares`).
 *
 * Notifications always open the non-hijacking preview flow (`soulbeet://share/<batch_id>?notif=<id>`
 * or `soulbeet://notifications`) and carry `extras["notification_id"]` so active notifications can
 * be accurately reconciled or cancelled when read on another device or on sign-out.
 */
object ShareNotificationManager {

    const val CHANNEL_ID: String = "soulbeet_shares"
    const val CHANNEL_NAME: String = "Shared Music"
    const val GROUP_KEY: String = "soulbeet_shares"
    const val EXTRA_NOTIFICATION_ID: String = "notification_id"
    const val EXTRA_BATCH_ID: String = "batch_id"
    const val BATCH_TAG_PREFIX: String = "share:"
    const val SUMMARY_TAG: String = "share:summary"
    const val SUMMARY_NOTIFICATION_ID: Int = 0x5342_5355
    private const val SUMMARY_REQUEST_CODE: Int = 0x5342_5356
    private const val MAX_SUMMARY_LINES: Int = 5

    fun tagForBatch(batchId: String): String = "$BATCH_TAG_PREFIX$batchId"

    fun notificationIdFor(notificationId: String): Int {
        val hash = notificationId.hashCode()
        return if (hash == SUMMARY_NOTIFICATION_ID) hash xor 1 else hash
    }

    fun requestCodeFor(notificationId: String): Int {
        val hash = notificationId.hashCode()
        return if (hash == SUMMARY_REQUEST_CODE) hash xor 1 else hash
    }

    fun ensureChannel(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val localizedCtx = LocalizedContext.wrap(context, LocalizedContext.readSavedLocaleTag(context))
        val nm = localizedCtx.getSystemService(NotificationManager::class.java)
            ?: context.getSystemService(NotificationManager::class.java)
            ?: return
        val channel = NotificationChannel(
            CHANNEL_ID,
            localizedCtx.getString(R.string.android_notif_channel_shared_music),
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = localizedCtx.getString(R.string.android_notif_channel_shared_music_desc)
        }
        nm.createNotificationChannel(channel)
    }

    fun hasPostNotificationsPermission(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
    }

    fun buildShareUri(batchId: String, notificationId: String?): Uri =
        Uri.Builder()
            .scheme(IncomingIntentRouter.SCHEME_SOULBEET)
            .authority(IncomingIntentRouter.HOST_SHARE)
            .appendPath(batchId)
            .apply {
                val cleanNotif = notificationId?.trim()?.takeIf { it.isNotEmpty() }
                if (cleanNotif != null) {
                    appendQueryParameter("notif", cleanNotif)
                }
            }
            .build()

    fun buildNotificationsInboxUri(): Uri =
        Uri.Builder()
            .scheme(IncomingIntentRouter.SCHEME_SOULBEET)
            .authority(IncomingIntentRouter.HOST_NOTIFICATIONS)
            .build()

    fun buildShareIntent(
        context: Context,
        batchId: String,
        notificationId: String?,
    ): Intent = Intent(context, MainActivity::class.java).apply {
        action = Intent.ACTION_VIEW
        data = buildShareUri(batchId, notificationId)
        flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
    }

    fun buildNotificationsInboxIntent(context: Context): Intent =
        Intent(context, MainActivity::class.java).apply {
            action = Intent.ACTION_VIEW
            data = buildNotificationsInboxUri()
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }

    internal fun shouldReconcileUnreadPage(
        unreadCount: ULong,
        fetchedUnreadCount: Int,
        unreadOnly: Boolean,
        nextCursor: String?,
    ): Boolean = unreadCount == 0uL ||
        fetchedUnreadCount.toULong() >= unreadCount ||
        (unreadOnly && nextCursor == null)

    internal fun formatSummaryLine(title: String?, body: String?): String {
        val cleanTitle = title?.trim().orEmpty()
        val cleanBody = body?.trim().orEmpty()
        return when {
            cleanTitle.isNotEmpty() && cleanBody.isNotEmpty() -> "$cleanTitle: $cleanBody"
            cleanTitle.isNotEmpty() -> cleanTitle
            else -> cleanBody
        }
    }

    @SuppressLint("MissingPermission")
    fun postSingleShare(
        context: Context,
        notificationId: String,
        batchId: String,
        title: String,
        body: String,
        silent: Boolean = false,
        updateGroupSummary: Boolean = true,
    ): Boolean {
        val cleanNotifId = notificationId.trim()
        val cleanBatchId = batchId.trim()
        if (cleanNotifId.isEmpty() || cleanBatchId.isEmpty()) return false
        val localizedCtx = LocalizedContext.wrap(context, LocalizedContext.readSavedLocaleTag(context))
        ensureChannel(localizedCtx)
        if (!hasPostNotificationsPermission(localizedCtx)) return false

        val intent = buildShareIntent(localizedCtx, cleanBatchId, cleanNotifId)
        val pendingIntent = PendingIntent.getActivity(
            localizedCtx,
            requestCodeFor(cleanNotifId),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val extras = Bundle().apply {
            putString(EXTRA_NOTIFICATION_ID, cleanNotifId)
            putString(EXTRA_BATCH_ID, cleanBatchId)
        }
        val notification = NotificationCompat.Builder(localizedCtx, CHANNEL_ID)
            .setSmallIcon(org.soulbeet.media.R.drawable.ic_auto_notification)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setCategory(NotificationCompat.CATEGORY_SOCIAL)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setAutoCancel(true)
            .setGroup(GROUP_KEY)
            .setGroupAlertBehavior(
                if (silent) NotificationCompat.GROUP_ALERT_SUMMARY else NotificationCompat.GROUP_ALERT_ALL,
            )
            .setSilent(silent)
            .setContentIntent(pendingIntent)
            .addExtras(extras)
            .build()

        val posted = runCatching {
            NotificationManagerCompat.from(context).notify(
                tagForBatch(cleanBatchId),
                notificationIdFor(cleanNotifId),
                notification,
            )
            true
        }.getOrDefault(false)
        if (posted && updateGroupSummary) {
            syncGroupSummaryFromActive(context, silent = true)
        }
        return posted
    }

    @SuppressLint("MissingPermission")
    fun postSummaryNotification(
        context: Context,
        count: Int,
        lines: List<String>,
        silent: Boolean = false,
    ): Boolean {
        if (count <= 0) return false
        val localizedCtx = LocalizedContext.wrap(context, LocalizedContext.readSavedLocaleTag(context))
        ensureChannel(localizedCtx)
        if (!hasPostNotificationsPermission(localizedCtx)) return false

        val intent = buildNotificationsInboxIntent(localizedCtx)
        val pendingIntent = PendingIntent.getActivity(
            localizedCtx,
            SUMMARY_REQUEST_CODE,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val title = localizedCtx.resources.getQuantityString(
            R.plurals.android_plural_notif_new_shared,
            count,
            count,
        )
        val cleanLines = lines.map { it.trim() }.filter { it.isNotEmpty() }
        val previewText = cleanLines.firstOrNull()
            ?: localizedCtx.getString(R.string.android_notif_tap_view_shared)
        val inboxStyle = NotificationCompat.InboxStyle()
            .setBigContentTitle(title)
        val shownLines = cleanLines.take(MAX_SUMMARY_LINES)
        for (line in shownLines) {
            inboxStyle.addLine(line)
        }
        val remaining = (count - shownLines.size).coerceAtLeast(0)
        if (remaining > 0 && shownLines.isNotEmpty()) {
            inboxStyle.setSummaryText(
                localizedCtx.getString(R.string.android_notif_plus_more, remaining),
            )
        }

        val notification = NotificationCompat.Builder(localizedCtx, CHANNEL_ID)
            .setSmallIcon(org.soulbeet.media.R.drawable.ic_auto_notification)
            .setContentTitle(title)
            .setContentText(previewText)
            .setStyle(inboxStyle)
            .setCategory(NotificationCompat.CATEGORY_SOCIAL)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setAutoCancel(true)
            .setGroup(GROUP_KEY)
            .setGroupSummary(true)
            .setGroupAlertBehavior(
                if (silent) NotificationCompat.GROUP_ALERT_CHILDREN else NotificationCompat.GROUP_ALERT_SUMMARY,
            )
            .setSilent(silent)
            .setContentIntent(pendingIntent)
            .build()

        return runCatching {
            NotificationManagerCompat.from(context).notify(
                SUMMARY_TAG,
                SUMMARY_NOTIFICATION_ID,
                notification,
            )
            true
        }.getOrDefault(false)
    }

    /**
     * Refreshes or clears the group summary notification so it reflects all currently active
     * child share notifications in the shade.
     */
    fun refreshGroupSummary(
        context: Context,
        fallbackCount: Int = 0,
        fallbackLines: List<String> = emptyList(),
        silent: Boolean = true,
    ): Boolean {
        val nm = context.getSystemService(NotificationManager::class.java)
        val active = if (nm != null) readActiveNotificationInfos(nm) else emptyList()
        val children = active.filter(::isShareChild)
        return when {
            children.size >= 2 -> {
                val lines = children.map { formatSummaryLine(it.title, it.text) }
                postSummaryNotification(
                    context = context,
                    count = children.size,
                    lines = lines,
                    silent = silent,
                )
            }
            fallbackCount >= 2 -> postSummaryNotification(
                context = context,
                count = fallbackCount,
                lines = fallbackLines,
                silent = silent,
            )
            else -> {
                nm?.let { manager ->
                    active.filter(::isShareSummary).forEach { manager.cancel(it.tag, it.id) }
                    manager.cancel(SUMMARY_TAG, SUMMARY_NOTIFICATION_ID)
                }
                false
            }
        }
    }

    private fun syncGroupSummaryFromActive(context: Context, silent: Boolean) {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        val children = readActiveNotificationInfos(nm).filter(::isShareChild)
        if (children.size >= 2) {
            val lines = children.map { formatSummaryLine(it.title, it.text) }
            postSummaryNotification(
                context = context,
                count = children.size,
                lines = lines,
                silent = silent,
            )
        }
    }

    /**
     * Reconciles active OS notifications in the shade against [activeUnreadNotificationIds].
     * Any share notification whose `extras["notification_id"]` is no longer unread is cancelled,
     * the group summary is updated silently when 2+ children remain, and the summary is cancelled
     * when 0 unread shares remain (or when 1 or fewer child share notifications remain).
     */
    fun reconcileActiveNotifications(
        context: Context,
        activeUnreadNotificationIds: Set<String>,
    ) {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        val active = readActiveNotificationInfos(nm)
        val targets = computeReconcileCancellations(active, activeUnreadNotificationIds)
        for (target in targets) {
            nm.cancel(target.tag, target.id)
        }
        if (targets.isNotEmpty()) {
            val cancelledKeys = targets.mapTo(HashSet()) { it.tag to it.id }
            val remainingChildren = active.filter { info ->
                isShareChild(info) && (info.tag to info.id) !in cancelledKeys
            }
            if (remainingChildren.size >= 2) {
                val lines = remainingChildren.map { formatSummaryLine(it.title, it.text) }
                postSummaryNotification(
                    context = context,
                    count = remainingChildren.size,
                    lines = lines,
                    silent = true,
                )
            }
        }
    }

    /**
     * Cancels any active share notification for [notificationId], updates the group summary if
     * 2+ other child share notifications remain, or cancels the summary when 1 or fewer remain.
     */
    fun cancelForNotificationId(context: Context, notificationId: String) {
        val cleanNotifId = notificationId.trim()
        if (cleanNotifId.isEmpty()) return
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        val active = readActiveNotificationInfos(nm)
        val targets = computeNotificationIdCancellations(active, cleanNotifId)
        for (target in targets) {
            nm.cancel(target.tag, target.id)
        }
        if (targets.isNotEmpty()) {
            val cancelledKeys = targets.mapTo(HashSet()) { it.tag to it.id }
            val remainingChildren = active.filter { info ->
                isShareChild(info) && (info.tag to info.id) !in cancelledKeys
            }
            if (remainingChildren.size >= 2) {
                val lines = remainingChildren.map { formatSummaryLine(it.title, it.text) }
                postSummaryNotification(
                    context = context,
                    count = remainingChildren.size,
                    lines = lines,
                    silent = true,
                )
            }
        }
    }

    /**
     * Cancels any active share notification for [batchId], updates the group summary if 2+ other
     * child share notifications remain, or cancels the summary when 1 or fewer remain.
     */
    fun cancelForBatch(context: Context, batchId: String) {
        val cleanBatchId = batchId.trim()
        if (cleanBatchId.isEmpty()) return
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        val active = readActiveNotificationInfos(nm)
        val targets = computeBatchCancellations(active, cleanBatchId)
        for (target in targets) {
            nm.cancel(target.tag, target.id)
        }
        if (targets.isNotEmpty()) {
            val cancelledKeys = targets.mapTo(HashSet()) { it.tag to it.id }
            val remainingChildren = active.filter { info ->
                isShareChild(info) && (info.tag to info.id) !in cancelledKeys
            }
            if (remainingChildren.size >= 2) {
                val lines = remainingChildren.map { formatSummaryLine(it.title, it.text) }
                postSummaryNotification(
                    context = context,
                    count = remainingChildren.size,
                    lines = lines,
                    silent = true,
                )
            }
        }
    }

    /**
     * Cancels every active Soulbeet share notification (children and summary) without affecting
     * unrelated notifications such as Media3 playback controls.
     */
    fun cancelAllShareNotifications(context: Context) {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        val active = readActiveNotificationInfos(nm)
        val targets = computeAllShareCancellations(active)
        for (target in targets) {
            nm.cancel(target.tag, target.id)
        }
        nm.cancel(SUMMARY_TAG, SUMMARY_NOTIFICATION_ID)
    }

    internal data class ActiveNotificationInfo(
        val tag: String?,
        val id: Int,
        val notificationIdExtra: String?,
        val groupKey: String?,
        val isGroupSummary: Boolean,
        val channelId: String?,
        val title: String? = null,
        val text: String? = null,
    )

    internal data class CancellationTarget(
        val tag: String?,
        val id: Int,
    )

    private fun readActiveNotificationInfos(nm: NotificationManager): List<ActiveNotificationInfo> =
        runCatching { nm.activeNotifications.orEmpty() }
            .getOrDefault(emptyArray())
            .map { sbn ->
                val notif = sbn.notification
                val isSummary = (notif.flags and Notification.FLAG_GROUP_SUMMARY) != 0
                val channelId = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    notif.channelId
                } else {
                    null
                }
                val title = notif.extras?.getCharSequence(Notification.EXTRA_TITLE)
                    ?.toString()
                    ?.trim()
                    ?.takeIf { it.isNotEmpty() }
                val text = notif.extras?.getCharSequence(Notification.EXTRA_TEXT)
                    ?.toString()
                    ?.trim()
                    ?.takeIf { it.isNotEmpty() }
                ActiveNotificationInfo(
                    tag = sbn.tag,
                    id = sbn.id,
                    notificationIdExtra = notif.extras?.getString(EXTRA_NOTIFICATION_ID)
                        ?.trim()
                        ?.takeIf { it.isNotEmpty() },
                    groupKey = notif.group,
                    isGroupSummary = isSummary,
                    channelId = channelId,
                    title = title,
                    text = text,
                )
            }

    private fun isShareSummary(info: ActiveNotificationInfo): Boolean =
        (info.tag == SUMMARY_TAG && info.id == SUMMARY_NOTIFICATION_ID) ||
            (info.groupKey == GROUP_KEY && info.isGroupSummary)

    private fun isShareChild(info: ActiveNotificationInfo): Boolean =
        !isShareSummary(info) && (
            info.tag?.startsWith(BATCH_TAG_PREFIX) == true ||
                info.notificationIdExtra != null ||
                info.channelId == CHANNEL_ID
            )

    internal fun computeReconcileCancellations(
        active: List<ActiveNotificationInfo>,
        activeUnreadNotificationIds: Set<String>,
    ): List<CancellationTarget> {
        val summaries = active.filter(::isShareSummary)
        val children = active.filter(::isShareChild)
        val toCancel = ArrayList<CancellationTarget>()
        var remainingChildren = 0
        for (child in children) {
            val notifId = child.notificationIdExtra
            if (notifId == null || notifId !in activeUnreadNotificationIds) {
                toCancel.add(CancellationTarget(child.tag, child.id))
            } else {
                remainingChildren++
            }
        }
        val shouldCancelSummary = activeUnreadNotificationIds.isEmpty() ||
            (children.isNotEmpty() && remainingChildren <= 1)
        if (shouldCancelSummary) {
            for (summary in summaries) {
                toCancel.add(CancellationTarget(summary.tag, summary.id))
            }
        }
        return toCancel
    }

    internal fun computeNotificationIdCancellations(
        active: List<ActiveNotificationInfo>,
        notificationId: String,
    ): List<CancellationTarget> {
        val summaries = active.filter(::isShareSummary)
        val children = active.filter(::isShareChild)
        val toCancel = ArrayList<CancellationTarget>()
        var remainingChildren = 0
        for (child in children) {
            if (child.notificationIdExtra == notificationId) {
                toCancel.add(CancellationTarget(child.tag, child.id))
            } else {
                remainingChildren++
            }
        }
        if (toCancel.isNotEmpty() && remainingChildren <= 1) {
            for (summary in summaries) {
                toCancel.add(CancellationTarget(summary.tag, summary.id))
            }
        }
        return toCancel
    }

    internal fun computeBatchCancellations(
        active: List<ActiveNotificationInfo>,
        batchId: String,
    ): List<CancellationTarget> {
        val targetTag = tagForBatch(batchId)
        val summaries = active.filter(::isShareSummary)
        val children = active.filter(::isShareChild)
        val toCancel = ArrayList<CancellationTarget>()
        var remainingChildren = 0
        for (child in children) {
            if (child.tag == targetTag) {
                toCancel.add(CancellationTarget(child.tag, child.id))
            } else {
                remainingChildren++
            }
        }
        if (toCancel.isNotEmpty() && remainingChildren <= 1) {
            for (summary in summaries) {
                toCancel.add(CancellationTarget(summary.tag, summary.id))
            }
        }
        return toCancel
    }

    internal fun computeAllShareCancellations(
        active: List<ActiveNotificationInfo>,
    ): List<CancellationTarget> = active
        .filter { isShareSummary(it) || isShareChild(it) || it.groupKey == GROUP_KEY }
        .map { CancellationTarget(it.tag, it.id) }
}
