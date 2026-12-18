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
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import org.soulbeet.app.MainActivity
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import com.google.common.util.concurrent.SettableFuture
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runTest
import org.soulbeet.app.MediaControllerBridge
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.LocalizedContext

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ShareNotificationManagerTest {

    @Before
    fun resetSavedLocale() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        LocalizedContext.writeSavedLocaleTag(app, null)
    }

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

        // n-1 read on Web, n-2 still unread (only 1 child left) -> cancel n-1 AND stale summary, keep n-2 and playback
        val partialCancelOneLeft = ShareNotificationManager.computeReconcileCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
            activeUnreadNotificationIds = setOf("n-2"),
        )
        assertEquals(
            listOf(
                ShareNotificationManager.CancellationTarget("share:b-1", child1.id),
                ShareNotificationManager.CancellationTarget(
                    ShareNotificationManager.SUMMARY_TAG,
                    ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
                ),
            ),
            partialCancelOneLeft,
        )

        val child3 = ShareNotificationManager.ActiveNotificationInfo(
            tag = "share:b-3",
            id = ShareNotificationManager.notificationIdFor("n-3"),
            notificationIdExtra = "n-3",
            groupKey = ShareNotificationManager.GROUP_KEY,
            isGroupSummary = false,
            channelId = ShareNotificationManager.CHANNEL_ID,
        )
        // n-1 read on Web, n-2 and n-3 still unread (2 children left) -> cancel only n-1, keep summary for refresh
        val partialCancelTwoLeft = ShareNotificationManager.computeReconcileCancellations(
            active = listOf(mediaPlayback, child1, child2, child3, summary),
            activeUnreadNotificationIds = setOf("n-2", "n-3"),
        )
        assertEquals(
            listOf(ShareNotificationManager.CancellationTarget("share:b-1", child1.id)),
            partialCancelTwoLeft,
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

        // cancelForNotificationId with 3 children cancels only matching notification and keeps summary
        val notifIdCancelThree = ShareNotificationManager.computeNotificationIdCancellations(
            active = listOf(mediaPlayback, child1, child2, child3, summary),
            notificationId = "n-1",
        )
        assertEquals(
            listOf(ShareNotificationManager.CancellationTarget("share:b-1", child1.id)),
            notifIdCancelThree,
        )
        // cancelForNotificationId leaving 1 child cancels both matching notification and stale summary
        val notifIdCancelTwo = ShareNotificationManager.computeNotificationIdCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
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
            notifIdCancelTwo,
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

        // cancelForBatch cancels matching batch; keeps summary when 2+ children remain, clears when <= 1 remain
        val batchCancelThree = ShareNotificationManager.computeBatchCancellations(
            active = listOf(mediaPlayback, child1, child2, child3, summary),
            batchId = "b-1",
        )
        assertEquals(
            listOf(ShareNotificationManager.CancellationTarget("share:b-1", child1.id)),
            batchCancelThree,
        )
        val batchCancelTwo = ShareNotificationManager.computeBatchCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
            batchId = "b-1",
        )
        assertEquals(
            listOf(
                ShareNotificationManager.CancellationTarget("share:b-1", child1.id),
                ShareNotificationManager.CancellationTarget(
                    ShareNotificationManager.SUMMARY_TAG,
                    ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
                ),
            ),
            batchCancelTwo,
        )

        // cancelAllShareNotifications skips mediaPlayback
        val allShareCancel = ShareNotificationManager.computeAllShareCancellations(
            active = listOf(mediaPlayback, child1, child2, summary),
        )
        assertEquals(3, allShareCancel.size)
        assertFalse(allShareCancel.any { it.id == mediaPlayback.id })
    }

    @Test
    fun groupedChildAndSummaryLifecycleHandlesTapPartialReadAndAllRead() {
        val context = ApplicationProvider.getApplicationContext<Application>()
        val shadowApp = Shadows.shadowOf(context)
        shadowApp.grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS)
        val nm = context.getSystemService(NotificationManager::class.java)
        val shadowNm = Shadows.shadowOf(nm)

        // 1. Existing child notif1 posted alone -> no group summary yet
        assertTrue(
            ShareNotificationManager.postSingleShare(
                context = context,
                notificationId = "n-1",
                batchId = "b-1",
                title = "Alice shared a track",
                body = "Teardrop",
                silent = false,
            ),
        )
        assertNotNull(shadowNm.getNotification("share:b-1", ShareNotificationManager.notificationIdFor("n-1")))
        assertEquals(
            null,
            shadowNm.getNotification(
                ShareNotificationManager.SUMMARY_TAG,
                ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
            ),
        )

        // 2. Poll receives notif2 (alerting) and notif3 (silenced) + refreshes summary for all 3 active children
        assertTrue(
            ShareNotificationManager.postSingleShare(
                context = context,
                notificationId = "n-2",
                batchId = "b-2",
                title = "Bob shared a track",
                body = "Angel",
                silent = false,
            ),
        )
        assertTrue(
            ShareNotificationManager.postSingleShare(
                context = context,
                notificationId = "n-3",
                batchId = "b-3",
                title = "Carol shared an album",
                body = "Discovery",
                silent = true,
            ),
        )
        assertTrue(ShareNotificationManager.refreshGroupSummary(context, silent = true))

        val summary3 = shadowNm.getNotification(
            ShareNotificationManager.SUMMARY_TAG,
            ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
        )
        assertNotNull(summary3)
        assertEquals("3 new shared items", summary3.extras.getCharSequence(android.app.Notification.EXTRA_TITLE)?.toString())

        // Edge case 1: tapping notif1 cancels notif1 ONLY and updates summary for notif2 + notif3
        ShareNotificationManager.cancelForBatch(context, "b-1")
        assertEquals(null, shadowNm.getNotification("share:b-1", ShareNotificationManager.notificationIdFor("n-1")))
        assertNotNull(shadowNm.getNotification("share:b-2", ShareNotificationManager.notificationIdFor("n-2")))
        assertNotNull(shadowNm.getNotification("share:b-3", ShareNotificationManager.notificationIdFor("n-3")))
        val summary2 = shadowNm.getNotification(
            ShareNotificationManager.SUMMARY_TAG,
            ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
        )
        assertNotNull("Summary must remain for 2 unread children", summary2)
        assertEquals("2 new shared items", summary2.extras.getCharSequence(android.app.Notification.EXTRA_TITLE)?.toString())

        // Edge case 2: notif2 read on Web while notif3 stays unread -> cancels notif2 and removes stale summary
        ShareNotificationManager.reconcileActiveNotifications(context, setOf("n-3"))
        assertEquals(null, shadowNm.getNotification("share:b-2", ShareNotificationManager.notificationIdFor("n-2")))
        assertNotNull("Unread notif3 must remain in shade", shadowNm.getNotification("share:b-3", ShareNotificationManager.notificationIdFor("n-3")))
        assertEquals(
            "Stale summary must be removed when only 1 child remains",
            null,
            shadowNm.getNotification(
                ShareNotificationManager.SUMMARY_TAG,
                ShareNotificationManager.SUMMARY_NOTIFICATION_ID,
            ),
        )

        // Edge case 3: all read on Web -> remaining child and any summary are cancelled
        ShareNotificationManager.reconcileActiveNotifications(context, emptySet())
        assertTrue("All share notifications must be cleared when unread set is empty", shadowNm.allNotifications.isEmpty())
    }

    @Test
    fun shouldReconcileUnreadPageSkipsTruncatedPages() {
        assertTrue(ShareNotificationManager.shouldReconcileUnreadPage(0uL, 0, unreadOnly = false, nextCursor = "50"))
        assertTrue(ShareNotificationManager.shouldReconcileUnreadPage(3uL, 3, unreadOnly = false, nextCursor = "50"))
        assertTrue(ShareNotificationManager.shouldReconcileUnreadPage(20uL, 19, unreadOnly = true, nextCursor = null))
        assertFalse(
            "Must not reconcile when unread-only page is truncated by page limit",
            ShareNotificationManager.shouldReconcileUnreadPage(25uL, 20, unreadOnly = true, nextCursor = "20"),
        )
        assertFalse(
            "Must not reconcile when mixed page did not include all unread notifications",
            ShareNotificationManager.shouldReconcileUnreadPage(10uL, 4, unreadOnly = false, nextCursor = "50"),
        )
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

    @Test
    fun mediaControllerBridgeDispatchEnqueueChunksSerializesFuturesAndStopsOnFailureOrInvalidation() = runTest {
        val tracks = (0 until 120).toList()
        val ops = MediaControllerBridge.planEnqueueChunks(
            items = tracks,
            enqueueNext = true,
            isQueueEmpty = true,
            chunkSize = 50,
        )
        val futures = mutableListOf<SettableFuture<SessionResult>>()
        val delivered = mutableListOf<Int>()

        val job = async {
            MediaControllerBridge.dispatchEnqueueChunks(ops) { op ->
                delivered.addAll(op.chunk)
                SettableFuture.create<SessionResult>().also { futures.add(it) }
            }
        }
        testScheduler.runCurrent()
        assertEquals("Only chunk 0 may be in flight before its future completes", 1, futures.size)
        assertEquals((0 until 50).toList(), delivered)

        futures[0].set(SessionResult(SessionResult.RESULT_SUCCESS))
        testScheduler.runCurrent()
        assertEquals("Chunk 1 must start only after chunk 0 succeeds", 2, futures.size)
        assertEquals((0 until 100).toList(), delivered)

        futures[1].set(SessionResult(SessionResult.RESULT_SUCCESS))
        testScheduler.runCurrent()
        assertEquals(3, futures.size)
        assertEquals(tracks, delivered)

        futures[2].set(SessionResult(SessionResult.RESULT_SUCCESS))
        assertTrue(job.await())

        // Non-SUCCESS result stops remaining chunks.
        val failDelivered = mutableListOf<Int>()
        val failResult = MediaControllerBridge.dispatchEnqueueChunks(ops) { op ->
            failDelivered.addAll(op.chunk)
            SettableFuture.create<SessionResult>().apply {
                set(SessionResult(SessionError.ERROR_INVALID_STATE))
            }
        }
        assertFalse(failResult)
        assertEquals((0 until 50).toList(), failDelivered)

        // Invalidation between chunks stops remaining chunks.
        var valid = true
        val invalidatedDelivered = mutableListOf<Int>()
        val invalidatedResult = MediaControllerBridge.dispatchEnqueueChunks(
            ops = ops,
            isStillValid = { valid },
        ) { op ->
            invalidatedDelivered.addAll(op.chunk)
            valid = false
            SettableFuture.create<SessionResult>().apply {
                set(SessionResult(SessionResult.RESULT_SUCCESS))
            }
        }
        assertFalse(invalidatedResult)
        assertEquals((0 until 50).toList(), invalidatedDelivered)
    }
}
