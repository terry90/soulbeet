package org.soulbeet.app

import android.app.Application
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.IncomingRoute
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ShareNotificationStateStore
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiShareBatchDetail
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus
import org.soulbeet.core.FfiShareNotificationPayload
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.corebindings.CoreClient
import java.io.File

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ShareNotificationsViewModelTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    private val testDispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(testDispatcher)

    private suspend fun TestScope.newViewModel(
        core: ShareBatchFakeCoreClient = ShareBatchFakeCoreClient(),
        storeFileName: String = "vm_share_notif.preferences_pb",
    ): Pair<MainViewModel, ShareNotificationStateStore> {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = models.own(MainViewModel(app))
        val ds = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { File(tempFolder.root, storeFileName) },
        )
        val store = ShareNotificationStateStore(ds)
        vm.shareNotificationStateStore = store
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        models.started(vm)
        return vm to store
    }

    private fun configuredCfg(): PersistedAppConfig = PersistedAppConfig(
        serverUrl = "https://music.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "tok-abc",
        username = "alice",
        deviceId = "android-1",
    )

    private fun sampleTrack(id: String, albumId: String? = "al-1"): FfiTrack = FfiTrack(
        id = id,
        title = "Track $id",
        artistId = "ar-1",
        artistName = "Artist",
        albumId = albumId,
        albumName = "Album",
        trackNumber = 1L,
        discNumber = 1L,
        durationSecs = 200L,
        year = 2024L,
        genre = "Electronic",
        bitRate = 320L,
        suffix = "flac",
        contentType = "audio/flac",
        sizeBytes = 10_000_000L,
        coverArtId = id,
        path = "/music/$id.flac",
        starred = false,
        userRating = 0L,
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = false,
        rgTrackGain = null,
        rgAlbumGain = null,
        rgTrackPeak = null,
        rgAlbumPeak = null,
        updatedAt = 0L,
    )

    private class ShareBatchFakeCoreClient(
        private val initialTracks: Map<String, FfiTrack> = emptyMap(),
        batches: Map<String, FfiShareBatchDetail> = emptyMap(),
        private val delegate: CoreClient = ConnectRemoteControlTest.StubCoreClient(tracks = initialTracks),
    ) : CoreClient by delegate {
        val batches = batches.toMutableMap()
        val localTracks = LinkedHashMap<String, FfiTrack>(initialTracks)
        val syncedSongIds = mutableListOf<String>()
        val markedReadIds = mutableListOf<String>()
        val syncedAlbumTracks = HashMap<String, List<FfiTrack>>()

        override suspend fun getTracksByIds(ids: List<String>): List<FfiTrack> =
            ids.mapNotNull { localTracks[it] }

        override suspend fun syncSongById(songId: String): FfiTrack? {
            syncedSongIds.add(songId)
            val added = syncedAlbumTracks[songId].orEmpty()
            added.forEach { localTracks[it.id] = it }
            return localTracks[songId]
        }

        override suspend fun getShareBatch(
            batchId: String,
            recipientUserId: String?,
        ): FfiShareBatchDetail = batches[batchId] ?: throw IllegalStateException("missing batch")

        override suspend fun markNotificationsRead(ids: List<String>, all: Boolean): ULong {
            markedReadIds.addAll(ids)
            return 0uL // No unread messages remain.
        }
    }

    @Test
    fun deepLinkWhileSignedOutDefersAndPersistsThenConsumesAfterSignIn() = runTest(testDispatcher) {
        val batchDetail = FfiShareBatchDetail(
            batchId = "batch-deferred",
            senderUsername = "bob",
            recipientUsernames = listOf("alice"),
            isRecipient = true,
            createdAt = "2026-12-12T12:00:00Z",
            isAlbum = false,
            albumName = "Mezzanine",
            albumId = "al-1",
            coverArtId = "song-1",
            alreadyOwnedCount = 0u,
            indexingCount = 0u,
            tracks = listOf(
                FfiShareBatchTrack(
                    shareId = "sh-1",
                    title = "Teardrop",
                    artist = "Massive Attack",
                    album = "Mezzanine",
                    durationS = 330u,
                    songId = "song-1",
                    albumId = "al-1",
                    coverArtId = "song-1",
                    status = FfiShareBatchTrackStatus.READY,
                ),
            ),
        )
        val core = ShareBatchFakeCoreClient(batches = mapOf("batch-deferred" to batchDetail))
        val (vm, store) = newViewModel(core = core, storeFileName = "defer.preferences_pb")

        // Signed out / booting state
        vm.updateUiStateForTest { it.copy(isBooting = true, config = PersistedAppConfig()) }

        vm.handleIncomingRoute(
            IncomingRoute.OpenSharedBatch(batchId = "batch-deferred", notificationId = "notif-9"),
        )
        advanceUntilIdle()

        assertFalse("Sheet must stay closed while booting/signed out", vm.uiState.value.sharedBatch.isOpen)
        assertNotNull("Deep link must be persisted for OIDC process-death recovery", store.peekPendingDeepLink())
        assertEquals("batch-deferred", store.peekPendingDeepLink()?.batchId)

        // Simulate sign-in completing
        val cfg = configuredCfg()
        vm.updateUiStateForTest { it.copy(isBooting = false, config = cfg) }
        vm.consumePendingShareRouteIfReady(cfg)
        advanceUntilIdle()

        assertTrue("Deferred batch must open after sign-in", vm.uiState.value.sharedBatch.isOpen)
        assertEquals("batch-deferred", vm.uiState.value.sharedBatch.detail?.batchId)
        assertTrue("Matching notification must be marked read", "notif-9" in core.markedReadIds)
        // Verify persisted copy is also cleared (DataStore flushes asynchronously on IO).
        assertNull("Persisted deep link must be cleared after consumption", store.peekPendingDeepLink())
    }

    @Test
    fun enqueueTracksNextAndLastRouteToLocalOrRemoteConnect() = runTest(testDispatcher) {
        val (vm, _) = newViewModel(storeFileName = "enqueue.preferences_pb")
        val t1 = sampleTrack("s-1")
        val t2 = sampleTrack("s-2")

        val localNext = mutableListOf<List<String>>()
        val localLast = mutableListOf<List<String>>()
        val remoteCommands = mutableListOf<FfiConnectCommand>()

        vm.enqueueTracksNextLocalAction = { tracks, _, _ -> localNext.add(tracks.map { it.id }) }
        vm.enqueueTracksLastLocalAction = { tracks, _, _ -> localLast.add(tracks.map { it.id }) }
        vm.remoteCommandSender = { cmd -> remoteCommands.add(cmd) }

        // Local playback mode
        vm.updateUiStateForTest { it.copy(isBooting = false, config = configuredCfg(), controlledDeviceId = null) }
        vm.enqueueTracksNext(listOf(t1, t2))
        vm.enqueueTracksLast(listOf(t1, t2))

        assertEquals(listOf(listOf("s-1", "s-2")), localNext)
        assertEquals(listOf(listOf("s-1", "s-2")), localLast)
        assertTrue(remoteCommands.isEmpty())

        assertTrue(vm.uiState.value.notice?.isConfirmation == true)
        vm.openAddToPlaylist(t1)
        assertNull(vm.uiState.value.notice)
        vm.dismissAddToPlaylist()

        // Remote Connect control mode
        val remoteDev = FfiConnectDevice(
            deviceId = "web-1",
            name = "Desktop Browser",
            platform = FfiDevicePlatform.WEB,
            isActive = true,
            lastSeenUnix = 1L,
            snapshot = null,
        )
        vm.updateUiStateForTest {
            it.copy(
                controlledDeviceId = "web-1",
                connectState = FfiConnectState(
                    connected = true,
                    activeDeviceId = "web-1",
                    devices = listOf(remoteDev),
                    snapshots = emptyMap(),
                ),
            )
        }
        vm.enqueueTracksNext(listOf(t1, t2))
        vm.enqueueTracksLast(listOf(t1, t2))

        assertEquals(2, remoteCommands.size)
        assertEquals(FfiConnectCommand.EnqueueNext(listOf("s-1", "s-2"), null), remoteCommands[0])
        assertEquals(FfiConnectCommand.EnqueueLast(listOf("s-1", "s-2")), remoteCommands[1])

        assertNull("A pending remote command has not succeeded yet", vm.uiState.value.notice)
    }

    @Test
    fun sharedSongPickerUsesTheLibraryIdAndClearsOnANewShare() = runTest(testDispatcher) {
        val track = FfiShareBatchTrack(
            "share-1", "Angel", "Massive Attack", "Mezzanine", 378u,
            "song-1", "album-1", null, FfiShareBatchTrackStatus.READY,
        )
        val core = ShareBatchFakeCoreClient()
        val (vm, _) = newViewModel(core)
        vm.updateUiStateForTest {
            it.copy(config = configuredCfg(), sharedBatch = SharedBatchUiState(isOpen = true, batchId = "first"))
        }
        vm.openSharedTrackPlaylistPicker(track.copy(status = FfiShareBatchTrackStatus.INDEXING))
        assertNull(vm.uiState.value.addToPlaylist)
        vm.openSharedTrackPlaylistPicker(track.copy(status = FfiShareBatchTrackStatus.REMOVED))
        assertNull(vm.uiState.value.addToPlaylist)
        vm.openSharedTrackPlaylistPicker(track.copy(songId = " "))
        assertNull(vm.uiState.value.addToPlaylist)

        vm.openSharedTrackPlaylistPicker(track)
        val selected = requireNotNull(vm.uiState.value.addToPlaylist)
        assertEquals(PlaylistAddition("Angel", "Massive Attack", listOf("song-1")), selected)
        assertTrue(core.syncedSongIds.isEmpty())
        assertTrue(vm.uiState.value.sharedBatch.isOpen)

        vm.openSharedBatch("second")
        assertNull(vm.uiState.value.addToPlaylist)
        assertEquals("second", vm.uiState.value.sharedBatch.batchId)
        vm.closeSharedBatch()
    }

    @Test
    fun resolveShareTracksDeduplicatesMissingAlbumSyncCalls() = runTest(testDispatcher) {
        val t1 = sampleTrack("s-1", albumId = "al-shared")
        val t2 = sampleTrack("s-2", albumId = "al-shared")
        val t3 = sampleTrack("s-3", albumId = "al-shared")
        val core = ShareBatchFakeCoreClient(initialTracks = emptyMap())
        core.syncedAlbumTracks["s-1"] = listOf(t1, t2, t3)

        val (vm, _) = newViewModel(core = core, storeFileName = "hydrate.preferences_pb")
        val batchTracks = listOf(
            FfiShareBatchTrack("sh-1", "One", "Artist", "Album", 180u, "s-1", "al-shared", "s-1", FfiShareBatchTrackStatus.READY),
            FfiShareBatchTrack("sh-2", "Two", "Artist", "Album", 200u, "s-2", "al-shared", "s-2", FfiShareBatchTrackStatus.READY),
            FfiShareBatchTrack("sh-3", "Three", "Artist", "Album", 220u, "s-3", "al-shared", "s-3", FfiShareBatchTrackStatus.READY),
        )

        val resolved = vm.resolveShareTracksForLocalPlayback(batchTracks)

        assertEquals(listOf("s-1", "s-2", "s-3"), resolved.map { it.id })
        assertEquals(
            "Missing tracks sharing albumId should trigger only 1 syncSongById call",
            listOf("s-1"),
            core.syncedSongIds,
        )
    }

    @Test
    fun notificationPromptWaitsForStoredOptOut() = runTest(testDispatcher) {
        val data = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { File(tempFolder.root, "opt_out.preferences_pb") },
        )
        val store = ShareNotificationStateStore(data)
        store.setNotificationsEnabled(false)
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        vm.shareNotificationStateStore = store
        assertFalse(vm.uiState.value.shareNotificationPreferenceLoaded)
        val loaded = vm.uiState.first { it.shareNotificationPreferenceLoaded }
        assertFalse(loaded.shareNotificationsEnabled)
        vm.uiState.first { !it.isBooting }
        assertFalse(vm.uiState.value.shareNotificationsEnabled)
    }

    @Test
    fun foregroundNotificationCoalescesBurstsAndUpdatesUnreadCount() = runTest(testDispatcher) {
        val (vm, _) = newViewModel(storeFileName = "banner.preferences_pb")
        vm.updateUiStateForTest {
            it.copy(
                isBooting = false,
                config = configuredCfg(),
                shareNotificationsEnabled = true,
                shareNotificationPreferenceLoaded = true,
            )
        }

        val n1 = FfiUserNotification(
            id = "n-1",
            kind = "share_received",
            title = "Bob shared a track",
            body = "Teardrop · Massive Attack",
            sharePayload = FfiShareNotificationPayload(
                batchId = "b-1",
                senderUserId = "u-bob",
                senderUsername = "bob",
                isAlbum = false,
                trackCount = 1u,
                alreadyOwnedCount = 0u,
                leadTitle = "Teardrop",
                leadArtist = "Massive Attack",
                leadAlbum = "Mezzanine",
                leadSongId = "s-1",
                coverArtId = "s-1",
            ),
            createdAt = "2026-12-12T12:00:00Z",
            readAt = null,
        )
        val n2 = n1.copy(
            id = "n-2",
            title = "Carol shared an album",
            body = "Discovery · Daft Punk (14 tracks)",
            sharePayload = n1.sharePayload!!.copy(batchId = "b-2", senderUsername = "carol"),
        )

        vm.onForegroundNotificationReceived(n1, 1uL)
        assertEquals(1, vm.shareInbox.state.value.inbox.unread)
        assertEquals(LiveShares(n1), vm.shareInbox.state.value.card)

        vm.onForegroundNotificationReceived(n2, 2uL)
        assertEquals(2, vm.shareInbox.state.value.inbox.unread)
        assertEquals(LiveShares(n2, count = 2, oneSender = false), vm.shareInbox.state.value.card)

        vm.setShareNotificationsEnabled(false).join()
        assertNull("Turned off, nothing passes by any more", vm.shareInbox.state.value.card)
        assertEquals(2, vm.shareInbox.state.value.inbox.unread)
    }

    @Test
    fun aMessageIsReadOnceItsSongsAreThere() = runTest(testDispatcher) {
        val core = ShareBatchFakeCoreClient()
        // The inbox checks the stored session again when the songs arrive.
        val app = ApplicationProvider.getApplicationContext<Application>()
        val data = PreferenceDataStoreFactory.create(scope = backgroundScope) {
            File(tempFolder.root, "read_once.preferences_pb")
        }
        val prefs = AppPreferencesStore(app, { it }, { it }, data)
        val vm = models.own(MainViewModel(app, preferencesStore = prefs))
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        vm.uiState.first { !it.isBooting }
        vm.updateUiStateForTest { it.copy(isCompletingInitialSync = true) }
        val cfg = configuredCfg()
        prefs.saveSession(cfg.serverUrl, cfg.authKind, cfg.authToken, cfg.username)
        vm.uiState.first { it.config.isConfigured }
        vm.updateUiStateForTest { it.copy(isCompletingInitialSync = false) }
        val message = sharedSong("n-1", "Cold Frame")
        vm.shareInbox.arrived(message, showCard = true)

        vm.openNotification(message)
        advanceUntilIdle()
        assertTrue(vm.uiState.value.sharedBatch.isOpen)
        assertNotNull(vm.uiState.value.sharedBatch.error)
        assertNull(vm.shareInbox.state.value.card)
        assertEquals("The songs did not load", emptyList<String>(), core.markedReadIds)
        assertEquals(1, vm.shareInbox.state.value.inbox.unread)

        core.batches["b-n-1"] = FfiShareBatchDetail(
            batchId = "b-n-1", senderUsername = "Mina", recipientUsernames = listOf("alice"), isRecipient = true,
            createdAt = "2026-12-12T12:00:00Z", isAlbum = false, albumName = "Night Garden", albumId = null,
            coverArtId = null, alreadyOwnedCount = 0u, indexingCount = 0u, tracks = emptyList(),
        )
        vm.openNotification(message)
        advanceUntilIdle()
        assertEquals("b-n-1", vm.uiState.value.sharedBatch.detail?.batchId)
        assertEquals(listOf("n-1"), core.markedReadIds)
        assertEquals(0, vm.shareInbox.state.value.inbox.unread)
    }

    @Test
    fun signingOutLeavesNoMessageBehind() = runTest(testDispatcher) {
        val (vm, _) = newViewModel(storeFileName = "sign_out.preferences_pb")
        vm.updateUiStateForTest { it.copy(isBooting = false, config = configuredCfg()) }
        vm.shareInbox.arrived(sharedSong("n-1", "Cold Frame"), showCard = true)
        vm.shareInbox.open()

        vm.disconnectSession()
        advanceUntilIdle()

        val left = vm.shareInbox.state.value
        assertEquals(listOf(false, null, 0, 0), listOf(left.isOpen, left.card, left.inbox.unread, left.inbox.rows.size))
    }

    @Test
    fun shareNotificationsToggleCancelsAndReschedulesPeriodicWorker() = runTest(testDispatcher) {
        val (vm, store) = newViewModel(storeFileName = "toggle_work.preferences_pb")
        advanceUntilIdle()
        var scheduleCount = 0
        var cancelCount = 0
        vm.scheduleShareNotificationWorkAction = { scheduleCount++ }
        vm.cancelShareNotificationWorkAction = { cancelCount++ }

        vm.updateUiStateForTest { it.copy(isBooting = false, config = configuredCfg(), shareNotificationsEnabled = true) }

        vm.setShareNotificationsEnabled(false).join()
        advanceUntilIdle()
        assertFalse(store.isNotificationsEnabled())
        assertEquals(1, cancelCount)
        assertEquals(0, scheduleCount)

        vm.setShareNotificationsEnabled(true).join()
        advanceUntilIdle()
        assertTrue(store.isNotificationsEnabled())
        assertEquals(1, scheduleCount)

        // While offline, enabling share notifications must NOT schedule background work.
        vm.updateUiStateForTest { it.copy(config = configuredCfg().copy(offlineOnly = true)) }
        vm.setShareNotificationsEnabled(true).join()
        advanceUntilIdle()
        assertEquals(1, scheduleCount)
    }

    @Test
    fun offlineToggleCancelsWorkerAndReschedulesOnlyWhenNotificationsEnabled() = runTest(testDispatcher) {
        val (vm, store) = newViewModel(storeFileName = "offline_work.preferences_pb")
        advanceUntilIdle()
        var scheduleCount = 0
        var cancelCount = 0
        vm.scheduleShareNotificationWorkAction = { scheduleCount++ }
        vm.cancelShareNotificationWorkAction = { cancelCount++ }
        vm.setOfflineOnlyPrefAction = {}

        vm.updateUiStateForTest {
            it.copy(
                isBooting = false,
                config = configuredCfg().copy(offlineOnly = false),
                shareNotificationsEnabled = true,
            )
        }

        // Go offline -> cancels periodic share notification worker
        vm.setOfflineOnly(true).join()
        advanceUntilIdle()
        assertTrue(vm.uiState.value.config.offlineOnly)
        assertEquals(1, cancelCount)
        assertEquals(0, scheduleCount)

        // Disable share notifications while offline, then go back online -> must NOT reschedule
        store.setNotificationsEnabled(false)
        vm.setOfflineOnly(false).join()
        advanceUntilIdle()
        assertFalse(vm.uiState.value.config.offlineOnly)
        assertEquals(0, scheduleCount)
        assertEquals(2, cancelCount)

        // Enable notifications, toggle offline then online -> reschedules cleanly
        store.setNotificationsEnabled(true)
        vm.setOfflineOnly(true).join()
        advanceUntilIdle()
        assertTrue(vm.uiState.value.config.offlineOnly)
        assertEquals(3, cancelCount)

        vm.setOfflineOnly(false).join()
        advanceUntilIdle()
        assertFalse(vm.uiState.value.config.offlineOnly)
        assertEquals(1, scheduleCount)
    }

    @Test
    fun openSharedBatchAlbumClosesShareHistoryAndSettingsAndRespectsBatchGuard() = runTest(testDispatcher) {
        val albumDetail = FfiShareBatchDetail(
            batchId = "batch-album",
            senderUsername = "bob",
            recipientUsernames = listOf("alice"),
            isRecipient = true,
            createdAt = "2026-12-12T12:00:00Z",
            isAlbum = true,
            albumName = "Mezzanine",
            albumId = "al-mezz",
            coverArtId = "song-1",
            alreadyOwnedCount = 0u,
            indexingCount = 0u,
            tracks = listOf(
                FfiShareBatchTrack(
                    shareId = "sh-1",
                    title = "Angel",
                    artist = "Massive Attack",
                    album = "Mezzanine",
                    durationS = 378u,
                    songId = "song-1",
                    albumId = "al-mezz",
                    coverArtId = "song-1",
                    status = FfiShareBatchTrackStatus.READY,
                ),
            ),
        )
        val core = ShareBatchFakeCoreClient(batches = mapOf("batch-album" to albumDetail))
        val (vm, _) = newViewModel(core = core, storeFileName = "open_album.preferences_pb")
        vm.updateUiStateForTest {
            it.copy(
                isBooting = false,
                config = configuredCfg(),
                showSettingsSheet = true,
                shareHistory = it.shareHistory.copy(isOpen = true),
                sharedBatch = SharedBatchUiState(
                    isOpen = true,
                    batchId = "batch-album",
                    detail = albumDetail,
                ),
            )
        }

        vm.openSharedBatchAlbum()
        advanceUntilIdle()

        assertFalse("Shared batch sheet must close", vm.uiState.value.sharedBatch.isOpen)
        assertFalse("Share history sheet must close so album detail is visible", vm.uiState.value.shareHistory.isOpen)
        assertFalse("Settings sheet must close so album detail is visible", vm.uiState.value.showSettingsSheet)
        assertEquals("al-mezz", vm.uiState.value.selectedContainer?.id)
    }

    @Test
    fun closingSharedBatchMidActionCancelsStaleEnqueue() = runTest(testDispatcher) {
        val detail = FfiShareBatchDetail(
            batchId = "batch-guard",
            senderUsername = "bob",
            recipientUsernames = listOf("alice"),
            isRecipient = true,
            createdAt = "2026-12-12T12:00:00Z",
            isAlbum = false,
            albumName = "Mezzanine",
            albumId = "al-1",
            coverArtId = "s-1",
            alreadyOwnedCount = 0u,
            indexingCount = 0u,
            tracks = listOf(
                FfiShareBatchTrack(
                    shareId = "sh-1",
                    title = "Teardrop",
                    artist = "Massive Attack",
                    album = "Mezzanine",
                    durationS = 330u,
                    songId = "s-1",
                    albumId = "al-1",
                    coverArtId = "s-1",
                    status = FfiShareBatchTrackStatus.READY,
                ),
            ),
        )
        val core = ShareBatchFakeCoreClient(initialTracks = mapOf("s-1" to sampleTrack("s-1")))
        val (vm, _) = newViewModel(core = core, storeFileName = "batch_guard.preferences_pb")
        var enqueuedCount = 0
        vm.enqueueTracksNextLocalAction = { _, _, _ -> enqueuedCount++ }
        vm.updateUiStateForTest {
            it.copy(
                isBooting = false,
                config = configuredCfg(),
                sharedBatch = SharedBatchUiState(isOpen = true, batchId = "batch-guard", detail = detail),
            )
        }

        // Launch enqueue then immediately close the shared batch before hydration finishes
        vm.enqueueSharedBatchNext()
        vm.closeSharedBatch()
        advanceUntilIdle()

        assertEquals("Closed shared batch must cancel stale enqueue action", 0, enqueuedCount)
        assertFalse(vm.uiState.value.sharedBatch.isHydratingAction)
    }
}
