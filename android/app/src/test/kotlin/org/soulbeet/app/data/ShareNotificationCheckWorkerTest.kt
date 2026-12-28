package org.soulbeet.app.data

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.work.ListenableWorker
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiNotificationListPage
import org.soulbeet.core.FfiShareNotificationPayload
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.corebindings.CoreClient
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class ShareNotificationCheckWorkerTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    private var fakeNowMs: Long = 1_700_000_000_000L

    private fun TestScope.newStore(
        fileName: String = "worker_notif_state.preferences_pb",
    ): ShareNotificationStateStore {
        val ds = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { File(tempFolder.root, fileName) },
        )
        return ShareNotificationStateStore(ds, clockMs = { fakeNowMs })
    }

    private fun configuredConfig(
        offlineOnly: Boolean = false,
        username: String = "alice",
    ): PersistedAppConfig = PersistedAppConfig(
        serverUrl = "https://music.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "tok-123",
        username = username,
        offlineOnly = offlineOnly,
    )

    private fun sampleNotification(
        id: String,
        batchId: String,
        title: String = "Bob shared a track",
        body: String = "Teardrop · Massive Attack",
        createdAt: String = "2026-12-12T12:00:00Z",
    ): FfiUserNotification = FfiUserNotification(
        id = id,
        kind = "share_received",
        title = title,
        body = body,
        sharePayload = FfiShareNotificationPayload(
            batchId = batchId,
            senderUserId = "u-bob",
            senderUsername = "bob",
            isAlbum = false,
            trackCount = 1u,
            alreadyOwnedCount = 0u,
            leadTitle = "Teardrop",
            leadArtist = "Massive Attack",
            leadAlbum = "Mezzanine",
            leadSongId = "song-$id",
            coverArtId = "song-$id",
        ),
        createdAt = createdAt,
        readAt = null,
    )

    private class PollFakeCoreClient(
        var listHandler: suspend () -> FfiNotificationListPage,
        var offline: Boolean = false,
        private val delegate: CoreClient = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()),
    ) : CoreClient by delegate {
        override fun isOfflineOnly(): Boolean = offline

        override suspend fun listNotifications(
            limit: UInt?,
            offset: UInt?,
            unreadOnly: Boolean?,
        ): FfiNotificationListPage = listHandler()
    }

    @Test
    fun firstRunBaselineSeedsNotifiedEntriesSilentlyWithoutBuzzing() = runTest {
        val store = newStore("baseline.preferences_pb")
        val n1 = sampleNotification("n-1", "b-1")
        val n2 = sampleNotification("n-2", "b-2")
        val core = PollFakeCoreClient(
            listHandler = { FfiNotificationListPage(items = listOf(n1, n2), unreadCount = 2uL, nextCursor = null, newestId = null) },
        )
        var singlePosted = 0
        var summaryPosted = 0
        val reconciledSets = mutableListOf<Set<String>>()

        val result = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = { reconciledSets.add(it) },
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> singlePosted++; true },
            postSummaryNotification = { _, _, _ -> summaryPosted++; true },
        )

        assertEquals(ListenableWorker.Result.success(), result)
        assertEquals(0, singlePosted)
        assertEquals(0, summaryPosted)
        assertEquals(listOf(setOf("n-1", "n-2")), reconciledSets)
        val snap = store.getSnapshot()
        assertTrue(snap.baselineInitialized)
        assertEquals(mapOf("n-1" to "b-1", "n-2" to "b-2"), snap.notifiedEntries)
        assertTrue(snap.cachedPayloads.containsKey("b-1"))
    }

    @Test
    fun foregroundSkipsOsShadeAndBumpsInAppRefresh() = runTest {
        val store = newStore("foreground.preferences_pb")
        store.ensureAccountScope("https://music.example.com", "alice")
        store.markBaselineInitialized()
        val n1 = sampleNotification("n-fg", "b-fg")
        val core = PollFakeCoreClient(
            listHandler = { FfiNotificationListPage(items = listOf(n1), unreadCount = 1uL, nextCursor = null, newestId = null) },
        )
        var inAppNotified = 0
        var singlePosted = 0
        var summaryPosted = 0

        val result = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { true },
            onNotifyInAppChanged = { inAppNotified++ },
            reconcileActiveNotifications = {},
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> singlePosted++; true },
            postSummaryNotification = { _, _, _ -> summaryPosted++; true },
        )

        assertEquals(ListenableWorker.Result.success(), result)
        assertEquals(1, inAppNotified)
        assertEquals(0, singlePosted)
        assertEquals(0, summaryPosted)
    }

    @Test
    fun multipleNewNotificationsPostChildrenWithSingleAlertAndSilentSummary() = runTest {
        val store = newStore("summary.preferences_pb")
        store.ensureAccountScope("https://music.example.com", "alice")
        store.markBaselineInitialized(mapOf("n-old" to "b-old"))

        val nOld = sampleNotification("n-old", "b-old")
        val nNew1 = sampleNotification("n-new-1", "b-new-1", title = "Bob shared a track", body = "Track One · Artist")
        val nNew2 = sampleNotification("n-new-2", "b-new-2", title = "Carol shared an album", body = "LP · Artist (8 tracks)")
        val core = PollFakeCoreClient(
            listHandler = {
                FfiNotificationListPage(
                    items = listOf(nOld, nNew1, nNew2),
                    unreadCount = 3uL,
                    nextCursor = null,
                    newestId = null,
                )
            },
        )
        val postedChildren = mutableListOf<Pair<String, Boolean>>()
        var summaryCount = 0
        var summaryLines: List<String> = emptyList()
        var summarySilent: Boolean? = null

        val result = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = {},
            cancelAllNotifications = {},
            postSingleShare = { notifId, _, _, _, silent ->
                postedChildren.add(notifId to silent)
                true
            },
            postSummaryNotification = { count, lines, silent ->
                summaryCount = count
                summaryLines = lines
                summarySilent = silent
                true
            },
        )

        assertEquals(ListenableWorker.Result.success(), result)
        assertEquals(
            "First new child alerts once; subsequent children are silenced",
            listOf("n-new-1" to false, "n-new-2" to true),
            postedChildren,
        )
        assertEquals(2, summaryCount)
        assertEquals(true, summarySilent)
        assertEquals(2, summaryLines.size)
        assertTrue(summaryLines[0].contains("Track One"))
        assertTrue(summaryLines[1].contains("LP"))
    }

    @Test
    fun truncatedUnreadPageSkipsShadeReconciliationToAvoidCancellingOlderUnread() = runTest {
        val store = newStore("truncated.preferences_pb")
        store.ensureAccountScope("https://music.example.com", "alice")
        store.markBaselineInitialized(mapOf("n-1" to "b-1"))

        val n1 = sampleNotification("n-1", "b-1")
        val core = PollFakeCoreClient(
            listHandler = {
                FfiNotificationListPage(
                    items = listOf(n1),
                    unreadCount = 25uL,
                    nextCursor = "20",
                    newestId = null,
                )
            },
        )
        var reconcileCalls = 0

        val result = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = { reconcileCalls++ },
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> true },
            postSummaryNotification = { _, _, _ -> true },
        )

        assertEquals(ListenableWorker.Result.success(), result)
        assertEquals("Truncated unread page must not reconcile active shade notifications", 0, reconcileCalls)
    }

    @Test
    fun singleNewNotificationPostsSingleShareAndReconcilesReadItems() = runTest {
        val store = newStore("single.preferences_pb")
        store.ensureAccountScope("https://music.example.com", "alice")
        store.markBaselineInitialized(mapOf("n-read-on-web" to "b-old"))

        val nNew = sampleNotification("n-new", "b-new")
        val core = PollFakeCoreClient(
            listHandler = { FfiNotificationListPage(items = listOf(nNew), unreadCount = 1uL, nextCursor = null, newestId = null) },
        )
        val posted = mutableListOf<Pair<String, Boolean>>()
        val reconciled = mutableListOf<Set<String>>()

        val result = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = { reconciled.add(it) },
            cancelAllNotifications = {},
            postSingleShare = { notifId, _, _, _, silent ->
                posted.add(notifId to silent)
                true
            },
            postSummaryNotification = { _, _, _ -> false },
        )

        assertEquals(ListenableWorker.Result.success(), result)
        assertEquals(listOf("n-new" to false), posted)
        assertEquals(listOf(setOf("n-new")), reconciled)
    }

    @Test
    fun auth401And403DoNotRetryWhileTransientErrorsRetryUpToLimit() = runTest {
        val store = newStore("errors.preferences_pb")
        store.ensureAccountScope("https://music.example.com", "alice")
        store.markBaselineInitialized()

        val refused = PollFakeCoreClient(listHandler = { throw org.soulbeet.media.SessionSignInRequired() })
        val refusedResult = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { refused },
            coreGetProvider = { refused },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = {},
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> true },
            postSummaryNotification = { _, _, _ -> true },
        )
        assertEquals(ListenableWorker.Result.success(), refusedResult)

        val core401 = PollFakeCoreClient(listHandler = { throw FfiException.ServerHttp(401u, "unauthorized") })
        val res401 = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { core401 },
            coreGetProvider = { core401 },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = {},
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> true },
            postSummaryNotification = { _, _, _ -> true },
        )
        assertEquals(ListenableWorker.Result.success(), res401)

        val core403 = PollFakeCoreClient(listHandler = { throw FfiException.ServerHttp(403u, "forbidden") })
        val res403 = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { core403 },
            coreGetProvider = { core403 },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = {},
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> true },
            postSummaryNotification = { _, _, _ -> true },
        )
        assertEquals(ListenableWorker.Result.success(), res403)

        val coreTransient = PollFakeCoreClient(listHandler = { throw FfiException.Http("timeout") })
        val resRetry = executeShareNotificationPoll(
            runAttemptCount = 1,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { coreTransient },
            coreGetProvider = { coreTransient },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = {},
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> true },
            postSummaryNotification = { _, _, _ -> true },
        )
        assertEquals(ListenableWorker.Result.retry(), resRetry)

        val resExhausted = executeShareNotificationPoll(
            runAttemptCount = ShareNotificationCheckWorker.MAX_RETRY_ATTEMPTS,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { coreTransient },
            coreGetProvider = { coreTransient },
            isExplicitlyUnconfiguredProvider = { false },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = {},
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> true },
            postSummaryNotification = { _, _, _ -> true },
        )
        assertFalse(resExhausted == ListenableWorker.Result.retry())
    }

    @Test
    fun midPollSignOutPreventsPostingNotification() = runTest {
        val store = newStore("signout_race.preferences_pb")
        store.ensureAccountScope("https://music.example.com", "alice")
        store.markBaselineInitialized()

        var signedOut = false
        val core = PollFakeCoreClient(
            listHandler = {
                signedOut = true
                FfiNotificationListPage(
                    items = listOf(sampleNotification("n-race", "b-race")),
                    unreadCount = 1uL,
                    nextCursor = null,
                    newestId = null,
                )
            },
        )
        var posted = false

        val result = executeShareNotificationPoll(
            runAttemptCount = 0,
            configProvider = { configuredConfig() },
            stateStore = store,
            coreAwaitProvider = { core },
            coreGetProvider = { if (signedOut) null else core },
            isExplicitlyUnconfiguredProvider = { signedOut },
            isAppInForegroundProvider = { false },
            onNotifyInAppChanged = {},
            reconcileActiveNotifications = {},
            cancelAllNotifications = {},
            postSingleShare = { _, _, _, _, _ -> posted = true; true },
            postSummaryNotification = { _, _, _ -> posted = true; true },
        )

        assertEquals(ListenableWorker.Result.success(), result)
        assertFalse("Must never post OS notification after mid-poll sign-out", posted)
    }
}
