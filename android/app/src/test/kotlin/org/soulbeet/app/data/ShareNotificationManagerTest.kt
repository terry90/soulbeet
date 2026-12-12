package org.soulbeet.app.data

import android.app.Application
import android.app.NotificationManager
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import org.soulbeet.app.MainActivity
import org.soulbeet.app.MediaControllerBridge
import org.soulbeet.media.AutoCustomActions

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ShareNotificationManagerTest {

    @Test
    fun deterministicIdsTagsAndIntentRoundTrip() {
        val context = ApplicationProvider.getApplicationContext<Application>()

        assertEquals("share:batch-42", ShareNotificationManager.tagForBatch("batch-42"))
        assertEquals(
            ShareNotificationManager.notificationIdFor("notif-1"),
            ShareNotificationManager.notificationIdFor("notif-1"),
        )
        assertNotEquals(
            ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
            ShareNotificationManager.notificationIdFor("notif-1"),
        )

        val shareIntent = ShareNotificationManager.buildShareIntent(context, "batch-42", "notif-1")
        assertEquals(Intent.ACTION_VIEW, shareIntent.action)
        assertEquals(MainActivity::class.java.name, shareIntent.component?.className)
        assertEquals(
            Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP,
            shareIntent.flags,
        )
        assertEquals(
            IncomingRoute.OpenSharedBatch(batchId = "batch-42", notificationId = "notif-1"),
            IncomingIntentRouter.parseIntent(shareIntent),
        )

        val inboxIntent = ShareNotificationManager.buildNotificationsInboxIntent(context)
        assertEquals(Intent.ACTION_VIEW, inboxIntent.action)
        assertEquals(MainActivity::class.java.name, inboxIntent.component?.className)
        assertEquals(
            IncomingRoute.OpenNotificationsInbox,
            IncomingIntentRouter.parseIntent(inboxIntent),
        )
    }

    @Test
    fun ensureChannelRegistersSharedMusicChannel() {
        val context = ApplicationProvider.getApplicationContext<Application>()
        ShareNotificationManager.ensureChannel(context)

        val nm = context.getSystemService(NotificationManager::class.java)
        val channel = nm.getNotificationChannel(ShareNotificationManager.CHANNEL_ID)
        assertNotNull(channel)
        assertEquals(ShareNotificationManager.CHANNEL_NAME, channel.name.toString())
        assertEquals(NotificationManager.IMPORTANCE_DEFAULT, channel.importance)
    }

    @Test
    fun postSingleAndSummaryRespectPostNotificationsPermissionOnApi34() {
        val context = ApplicationProvider.getApplicationContext<Application>()
        val shadowApp = Shadows.shadowOf(context)
        val nm = context.getSystemService(NotificationManager::class.java)
        val shadowNm = Shadows.shadowOf(nm)

        // Without POST_NOTIFICATIONS permission granted -> returns false and posts nothing
        shadowApp.denyPermissions(android.Manifest.permission.POST_NOTIFICATIONS)
        assertFalse(
            ShareNotificationManager.postSingleShare(
                context = context,
                notificationId = "n-1",
                batchId = "b-1",
                title = "alice shared a track",
                body = "Teardrop · Massive Attack",
            ),
        )
        assertTrue(shadowNm.allNotifications.isEmpty())

        // With permission granted -> posts with expected tag, extras, group, and category
        shadowApp.grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS)
        assertTrue(
            ShareNotificationManager.postSingleShare(
                context = context,
                notificationId = "n-1",
                batchId = "b-1",
                title = "alice shared a track",
                body = "Teardrop · Massive Attack",
                silent = false,
            ),
        )
        val posted = shadowNm.getNotification(
            ShareNotificationManager.tagForBatch("b-1"),
            ShareNotificationManager.notificationIdFor("n-1"),
        )
        assertNotNull(posted)
        assertEquals("n-1", posted.extras.getString(ShareNotificationManager.EXTRA_NOTIFICATION_ID))
        assertEquals(ShareNotificationManager.GROUP_KEY, posted.group)
        assertEquals(android.app.Notification.GROUP_ALERT_ALL, posted.groupAlertBehavior)
        assertEquals(NotificationCompat.CATEGORY_SOCIAL, posted.category)
        assertTrue((posted.flags and android.app.Notification.FLAG_AUTO_CANCEL) != 0)

        // Silent single share (e.g. cold-start backfill) -> NotificationCompat.setSilent(true)
        // forces GROUP_ALERT_SUMMARY on non-summary notifications so no sound/vibration plays.
        assertTrue(
            ShareNotificationManager.postSingleShare(
                context = context,
                notificationId = "n-silent",
                batchId = "b-silent",
                title = "alice shared a track",
                body = "Angel · Massive Attack",
                silent = true,
            ),
        )
        val silentPosted = shadowNm.getNotification(
            ShareNotificationManager.tagForBatch("b-silent"),
            ShareNotificationManager.notificationIdFor("n-silent"),
        )
        assertNotNull(silentPosted)
        assertEquals(android.app.Notification.GROUP_ALERT_SUMMARY, silentPosted.groupAlertBehavior)

        assertTrue(
            ShareNotificationManager.postSummaryNotification(
                context = context,
                count = 3,
                lines = listOf("alice shared Teardrop", "bob shared Mezzanine"),
            ),
        )
        val summary = shadowNm.getNotification(
            ShareNotificationManager.SUMMARY_TAG,
            ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
        )
        assertNotNull(summary)
        assertTrue((summary.flags and android.app.Notification.FLAG_GROUP_SUMMARY) != 0)
    }

    @Test
    fun reconcileCancelsReadChildrenAndSummaryWithoutTouchingMediaPlaybackNotification() {
        val mediaPlayback = ShareNotificationManager.ActiveNotificationInfo(
            tag = null,
            id = 1001,
            notificationIdExtra = null,
            groupKey = null,
            isGroupSummary = false,
            channelId = "soulbeet_playback",
        )
        val child1 = ShareNotificationManager.ActiveNotificationInfo(
            tag = "share:b-1",
            id = ShareNotificationManager.notificationIdFor("n-1"),
            notificationIdExtra = "n-1",
            groupKey = ShareNotificationManager.GROUP_KEY,
            isGroupSummary = false,
            channelId = ShareNotificationManager.CHANNEL_ID,
        )
        val child2 = ShareNotificationManager.ActiveNotificationInfo(
            tag = "share:b-2",
            id = ShareNotificationManager.notificationIdFor("n-2"),
            notificationIdExtra = "n-2",
            groupKey = ShareNotificationManager.GROUP_KEY,
            isGroupSummary = false,
            channelId = ShareNotificationManager.CHANNEL_ID,
        )
        val summary = ShareNotificationManager.ActiveNotificationInfo(
            tag = ShareNotificationManager.SUMMARY_TAG,
            id = ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
            notificationIdExtra = null,
            groupKey = ShareNotificationManager.GROUP_KEY,
            isGroupSummary = true,
            channelId = ShareNotificationManager.CHANNEL_ID,
        )

        // n-1 read on Web, n-2 still unread -> cancel only n-1, keep n-2, summary, and playback
        val partialCancel = ShareNotificationManager.computeReconcileCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
            activeUnreadNotificationIds = setOf("n-2"),
        )
        assertEquals(
            listOf(ShareNotificationManager.CancellationTarget("share:b-1", child1.id)),
            partialCancel,
        )

        // All children read -> cancel both children AND summary, never media playback
        val allChildrenRead = ShareNotificationManager.computeReconcileCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
            activeUnreadNotificationIds = emptySet(),
        )
        assertEquals(
            listOf(
                ShareNotificationManager.CancellationTarget("share:b-1", child1.id),
                ShareNotificationManager.CancellationTarget("share:b-2", child2.id),
                ShareNotificationManager.CancellationTarget(
                    ShareNotificationManager.SUMMARY_TAG,
                    ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
                ),
            ),
            allChildrenRead,
        )

        // Standalone summary (WorkManager >1 shares collapsed) stays alive while unread remain,
        // and cancels when 0 unread remain.
        val keepStandaloneSummary = ShareNotificationManager.computeReconcileCancellations(
            active = listOf(mediaPlayback, summary),
            activeUnreadNotificationIds = setOf("n-10", "n-11"),
        )
        assertTrue(keepStandaloneSummary.isEmpty())

        val clearStandaloneSummary = ShareNotificationManager.computeReconcileCancellations(
            active = listOf(mediaPlayback, summary),
            activeUnreadNotificationIds = emptySet(),
        )
        assertEquals(
            listOf(
                ShareNotificationManager.CancellationTarget(
                    ShareNotificationManager.SUMMARY_TAG,
                    ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
                ),
            ),
            clearStandaloneSummary,
        )

        // cancelForNotificationId cancels only matching notification and leaves other unread intact
        val notifIdCancel = ShareNotificationManager.computeNotificationIdCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
            notificationId = "n-1",
        )
        assertEquals(
            listOf(ShareNotificationManager.CancellationTarget("share:b-1", child1.id)),
            notifIdCancel,
        )
        val lastChildNotifIdCancel = ShareNotificationManager.computeNotificationIdCancellations(
            active = listOf(mediaPlayback, child1, summary),
            notificationId = "n-1",
        )
        assertEquals(
            listOf(
                ShareNotificationManager.CancellationTarget("share:b-1", child1.id),
                ShareNotificationManager.CancellationTarget(
                    ShareNotificationManager.SUMMARY_TAG,
                    ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
                ),
            ),
            lastChildNotifIdCancel,
        )

        // cancelForBatch cancels matching batch and leaves others alone
        val batchCancel = ShareNotificationManager.computeBatchCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
            batchId = "b-1",
        )
        assertEquals(
            listOf(ShareNotificationManager.CancellationTarget("share:b-1", child1.id)),
            batchCancel,
        )

        // cancelAllShareNotifications skips mediaPlayback
        val allShareCancel = ShareNotificationManager.computeAllShareCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
        )
        assertEquals(3, allShareCancel.size)
        assertFalse(allShareCancel.any { it.id == mediaPlayback.id })
    }

    @Test
    fun mediaControllerBridgeChunkingPreservesOrderForLargeBatches() {
        val tracks = (0 until 120).toList()

        // Non-empty queue enqueueNext: reverse chunks with COMMAND_ENQUEUE_NEXT
        val nextNonEmpty = MediaControllerBridge.planEnqueueChunks(
            items = tracks,
            enqueueNext = true,
            isQueueEmpty = false,
            chunkSize = 50,
        )
        assertEquals(3, nextNonEmpty.size)
        assertTrue(nextNonEmpty.all { it.command == AutoCustomActions.COMMAND_ENQUEUE_NEXT })
        assertEquals((100 until 120).toList(), nextNonEmpty[0].chunk)
        assertEquals((50 until 100).toList(), nextNonEmpty[1].chunk)
        assertEquals((0 until 50).toList(), nextNonEmpty[2].chunk)

        // Empty queue enqueueNext: forward chunks (first ENQUEUE_NEXT, rest ENQUEUE_LAST)
        val nextEmpty = MediaControllerBridge.planEnqueueChunks(
            items = tracks,
            enqueueNext = true,
            isQueueEmpty = true,
            chunkSize = 50,
        )
        assertEquals(3, nextEmpty.size)
        assertEquals(AutoCustomActions.COMMAND_ENQUEUE_NEXT, nextEmpty[0].command)
        assertEquals(AutoCustomActions.COMMAND_ENQUEUE_LAST, nextEmpty[1].command)
        assertEquals(AutoCustomActions.COMMAND_ENQUEUE_LAST, nextEmpty[2].command)
        assertEquals((0 until 50).toList(), nextEmpty[0].chunk)
        assertEquals((50 until 100).toList(), nextEmpty[1].chunk)
        assertEquals((100 until 120).toList(), nextEmpty[2].chunk)

        // enqueueLast: forward chunks with COMMAND_ENQUEUE_LAST
        val lastOps = MediaControllerBridge.planEnqueueChunks(
            items = tracks,
            enqueueNext = false,
            isQueueEmpty = false,
            chunkSize = 50,
        )
        assertEquals(3, lastOps.size)
        assertTrue(lastOps.all { it.command == AutoCustomActions.COMMAND_ENQUEUE_LAST })
        assertEquals((0 until 50).toList(), lastOps[0].chunk)
        assertEquals((50 until 100).toList(), lastOps[1].chunk)
        assertEquals((100 until 120).toList(), lastOps[2].chunk)
    }
}
