package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.ui.noTransferDetails
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.media.PlaybackContinuation
import org.soulbeet.core.FfiAcquireAndPlayEvent
import org.soulbeet.core.FfiAcquireAndPlayStage
import org.soulbeet.core.FfiAcquireChoiceCandidate
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiAutoDownloadEvent
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDomainRevisions
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferNote
import org.soulbeet.core.FfiTransferProblem
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class AcquireAndSyncLifecycleTest {

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun MainViewModel.signIn() = updateUiStateForTest { st ->
        st.copy(
            config = PersistedAppConfig(
                serverUrl = "https://soulbeet.example",
                authKind = StoredAuthKind.COOKIE,
                authToken = "tok",
                username = "listener",
                deviceId = "dev-1",
                deviceName = "Pixel",
                offlineOnly = false,
            ),
        )
    }

    private fun sampleTrack(
        id: String = "song-1",
        title: String = "Instant Crush",
        artist: String = "Daft Punk",
        starred: Boolean = false,
        rating: Long = 0L,
        isDiscovery: Boolean = true,
    ) = FfiTrack(
        id = id,
        title = title,
        artistId = "art-1",
        artistName = artist,
        albumId = "alb-1",
        albumName = "Random Access Memories",
        trackNumber = 1L,
        discNumber = 1L,
        durationSecs = 337L,
        year = 2013L,
        genre = "Electronic",
        bitRate = 1000L,
        suffix = "flac",
        contentType = "audio/flac",
        sizeBytes = 35_000_000L,
        coverArtId = id,
        path = "/music/ram/05.flac",
        starred = starred,
        userRating = rating,
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = isDiscovery,
        rgTrackGain = null,
        rgAlbumGain = null,
        rgTrackPeak = null,
        rgAlbumPeak = null,
        updatedAt = 100L,
    )

    private fun sampleOnlineTrack(
        id: String = "deezer:track:99",
        mbid: String = "",
        title: String = "Instant Crush",
        artist: String = "Daft Punk",
    ) = FfiOnlineTrackMatch(
        id = id,
        mbid = mbid,
        releaseMbid = null,
        title = title,
        artist = artist,
        artistId = "deezer:artist:27",
        album = "Random Access Memories",
        albumId = "deezer:album:123",
        durationSecs = 337u,
        year = 2013u,
        coverUrl = null,
        variantLabel = null,
        provider = "deezer",
    )

    private fun sampleOnlineAlbum(
        id: String = "deezer:album:123",
        title: String = "Discovery",
        artist: String = "Daft Punk",
    ) = FfiOnlineAlbumMatch(
        id = id,
        title = title,
        artist = artist,
        artistId = "deezer:artist:27",
        releaseDate = "2001-03-12",
        coverUrl = null,
        mbid = null,
        releaseTypes = listOf("Album"),
        trackCount = 14u,
        provider = "deezer",
        nameKey = nameKey(artist, title),
        libraryKey = nameKey(artist, title),
    )

    private fun sampleSnapshot(
        songId: String? = "song-1",
        positionMs: ULong = 10_000uL,
        updatedAtMs: Long = 100_000L,
    ) = FfiPlaybackSnapshot(
        songId = songId,
        title = "Instant Crush",
        artist = "Daft Punk",
        album = "Random Access Memories",
        coverArtId = songId,
        isPlaying = true,
        positionMs = positionMs,
        durationMs = 240_000uL,
        queueSongIds = listOfNotNull(songId),
        queueEndless = emptyList(),
        queueIndex = 0u,
        queueWindowStart = 0u,
        volume = 1.0f,
        isPendingDiscovery = false,
        updatedAtUnix = updatedAtMs / 1_000L,
        updatedAtMs = updatedAtMs,
        shuffle = false,
        repeatMode = FfiConnectRepeatMode.OFF,
        muted = false,
        queueTracks = emptyList(),
        queueTracksOffset = 0u,
        endless = false,
    )

    private class NoOpPlaybackBridge : ConnectPlaybackBridge {
        override val isConnected: StateFlow<Boolean> = MutableStateFlow(false)
        override val playbackPositionMs: StateFlow<Long> = MutableStateFlow(0L)
        override val shuffleEnabled: StateFlow<Boolean> = MutableStateFlow(false)
        override val repeatMode: StateFlow<Int> = MutableStateFlow(0)
        override val queueItems: StateFlow<List<FfiConnectQueueItem>> = MutableStateFlow(emptyList())
        override val snapshotTriggerFlow: SharedFlow<Unit> = MutableSharedFlow()
        override fun play() = Unit
        override fun pause() = Unit
        override fun togglePlayPause() = Unit
        override fun skipNext() = Unit
        override fun skipPrevious() = Unit
        override fun seekTo(positionMs: Long) = Unit
        override fun setShuffleEnabled(enabled: Boolean) = Unit
        override fun setRepeatMode(repeatMode: Int) = Unit
        override fun setEndlessEnabled(enabled: Boolean) = Unit
        override fun playQueueIndex(index: Int) = Unit
        override fun removeQueueItemAt(index: Int) = Unit
        override fun enqueueNext(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) = Unit
        override fun enqueueLast(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) = Unit
        override fun replaceUpcoming(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) = Unit
        override fun playQueueAtPosition(
            tracks: List<FfiTrack>,
            startIndex: Int,
            startPositionMs: Long,
            autoPlay: Boolean,
            offlineIds: Set<String>,
            sourceLabel: String?,
            shuffle: Boolean?,
            repeatMode: Int?,
            isAlbumContext: Boolean,
            queueEndless: List<Boolean>,
            continuation: PlaybackContinuation?,
        ) = Unit
    }

    @Test
    fun resolveAcquireEventKeyCorrelatesByRequestIdThenMbidThenInFlightArtistTitle() {
        val deezerKey = acquireTrackKey(sampleOnlineTrack(id = "deezer:track:99", mbid = ""))
        val inFlightWithoutReqId = TrackAcquireState.InFlight(
            requestId = null,
            artist = "Daft Punk",
            title = "Instant Crush",
            plays = null,
        )
        val inFlightWithReqId = inFlightWithoutReqId.copy(requestId = "req-777")

        // 1. Primary correlation: exact requestId
        val byReq = resolveAcquireEventKey(
            states = mapOf(deezerKey to inFlightWithReqId),
            event = FfiAcquireAndPlayEvent(
                requestId = "req-777",
                artist = "Daft Punk",
                title = "Instant Crush",
                recordingMbid = null,
                stage = FfiAcquireAndPlayStage.Importing,
            ),
        )
        assertEquals(deezerKey, byReq.key)
        // Its file was lost, and the server went on with another source.
        val lost = TrackAcquireState.Failed("Lost", inFlightWithReqId)
        val later = resolveAcquireEventKey(
            states = mapOf(deezerKey to lost),
            event = FfiAcquireAndPlayEvent(
                requestId = "req-777", artist = "Daft Punk", title = "Instant Crush", recordingMbid = null,
                stage = FfiAcquireAndPlayStage.Importing,
            ),
        )
        assertEquals(deezerKey, later.key)

        // 2. Race fallback: WS event arrives before HTTP Started attaches requestId on provider-ID row
        val byRace = resolveAcquireEventKey(
            states = mapOf(deezerKey to inFlightWithoutReqId),
            event = FfiAcquireAndPlayEvent(
                requestId = "req-early",
                artist = "  daft  punk ",
                title = "INSTANT CRUSH",
                recordingMbid = null,
                stage = FfiAcquireAndPlayStage.Acquiring(
                    backendId = "slskd",
                    backendName = "Soulseek",
                    source = "peer_1",
                    quality = "FLAC",
                ),
            ),
        )
        assertEquals(deezerKey, byRace.key)
    }

    @Test
    fun optimisticRemoteSeekDoesNotClearOnStalePreSeekSnapshot() {
        val seekDispatchedAt = 50_000L
        val opt = 120_000L to seekDispatchedAt

        // Stale snapshot stamped BEFORE the seek was dispatched must NOT clear optimistic hold
        val staleSnap = sampleSnapshot(positionMs = 10_000uL, updatedAtMs = 49_500L)
        assertFalse(
            shouldClearOptimisticRemoteSeek(
                optimisticRemoteSeek = opt,
                incomingSnapshot = staleSnap,
                previousSongId = "song-1",
                nowMs = 50_400L,
            ),
        )

        // Fresh snapshot stamped AT OR AFTER dispatch DOES clear optimistic hold
        val freshSnap = sampleSnapshot(positionMs = 120_200uL, updatedAtMs = 50_300L)
        assertTrue(
            shouldClearOptimisticRemoteSeek(
                optimisticRemoteSeek = opt,
                incomingSnapshot = freshSnap,
                previousSongId = "song-1",
                nowMs = 50_400L,
            ),
        )

        // Track change clears immediately
        val nextTrackSnap = sampleSnapshot(songId = "song-2", positionMs = 0uL, updatedAtMs = 49_800L)
        assertTrue(
            shouldClearOptimisticRemoteSeek(
                optimisticRemoteSeek = opt,
                incomingSnapshot = nextTrackSnap,
                previousSongId = "song-1",
                nowMs = 50_200L,
            ),
        )

        // Hold expiry after 1.5s clears even if snapshot timestamps lag
        assertTrue(
            shouldClearOptimisticRemoteSeek(
                optimisticRemoteSeek = opt,
                incomingSnapshot = staleSnap,
                previousSongId = "song-1",
                nowMs = 51_600L,
            ),
        )
    }

    @Test
    fun patchTrackAcrossUiStateUpdatesOpenContainerMixSearchQueueAndDiscovery() {
        val track = sampleTrack(id = "s-1", starred = false, rating = 0L, isDiscovery = true)
        val mix = ContextualMixUi(
            slug = "balanced",
            kind = "rolling",
            i18nKey = "mix.rolling.balanced",
            title = "Fresh Picks",
            subtitle = "Curated for you",
            countryCode = null,
            localPct = null,
            ownedPct = 80,
            offlinePriority = false,
            excludeFromCoreTaste = false,
            steering = CultureSteeringOption.BALANCED,
            activeFrom = null,
            activeUntil = null,
            expiresAt = null,
            navidromePlaylistId = "pl-mix",
            trackCount = 1,
            targetTracks = 20,
        )
        val disc = FfiDiscoveryTrack(
            id = "dt-1",
            songId = "s-1",
            artist = track.artistName,
            title = track.title,
            album = track.albumName,
            folderPath = null,
            profileSlug = "balanced",
            mixSlug = "balanced",
            status = "pending",
            createdAt = null,
            expiresAt = null,
            reasonJson = null,
            excludeFromCoreTaste = false,
            updatedAt = 1L,
        )
        val initial = AppUiState(
            currentTrackDetails = track,
            currentDiscoveryInfo = disc,
            queueTracks = listOf(track),
            selectedContainer = ContainerDetailUi(
                id = "pl-1",
                kind = ContainerKind.USER_PLAYLIST,
                title = "Favorites",
                subtitle = "1 track",
                coverArtId = null,
                pinTarget = null,
                isPinned = false,
                tracks = listOf(track),
            ),
            selectedMixDetail = MixDetailUi(mix = mix, tracks = listOf(track), isLoading = false),
            inlineMixPreview = InlineMixPreviewUi(slug = "balanced", tracks = listOf(track), isLoading = false),
            searchResults = FfiSearchResults(
                query = "instant",
                offlineOnly = false,
                elapsedMs = 1uL,
                localTracks = listOf(track),
                localAlbums = emptyList(),
                localArtists = emptyList(),
                onlineTracks = emptyList(),
                onlineAlbums = emptyList(),
                onlineArtists = emptyList(),
                remoteProvider = null,
                remoteFallbackUsed = false,
            ),
            triageDeck = listOf(TriageCardItem(discovery = disc, track = track, isOfflineCached = false)),
        )

        // Keep + star + rate 5 updates every open surface immediately and clears discovery state
        val patched = patchTrackAcrossUiState(
            state = initial,
            songId = "s-1",
            starred = true,
            rating = 5,
            kept = true,
            dropped = false,
        )
        assertEquals(true, patched.currentTrackDetails?.starred)
        assertEquals(5L, patched.currentTrackDetails?.userRating)
        assertEquals(false, patched.currentTrackDetails?.isDiscovery)
        assertNull(patched.currentDiscoveryInfo)
        assertEquals(true, patched.selectedContainer?.tracks?.first()?.starred)
        assertEquals(5L, patched.selectedMixDetail?.tracks?.first()?.userRating)
        assertEquals(false, patched.inlineMixPreview?.tracks?.first()?.isDiscovery)
        assertEquals(true, patched.searchResults?.localTracks?.first()?.starred)
        assertEquals(true, patched.queueTracks.first().starred)
        assertTrue(patched.triageDeck.isEmpty())

        val restored = restoreStarToggle(patched, initial, "s-1", wasStarred = false)
        assertEquals(initial.triageDeck, restored.triageDeck)
        assertEquals(initial.currentDiscoveryInfo, restored.currentDiscoveryInfo)
        assertEquals(true, restored.currentTrackDetails?.isDiscovery)
        assertEquals(true, restored.queueTracks.first().isDiscovery)
        assertEquals(true, restored.selectedMixDetail?.tracks?.first()?.isDiscovery)
        assertEquals(false, restored.currentTrackDetails?.starred)
        assertTrue(restored.starredTracks.isEmpty())

        // Drop removes track from open container, mix, inline preview, search, and queue
        val dropped = patchTrackAcrossUiState(
            state = patched,
            songId = "s-1",
            starred = false,
            rating = null,
            kept = null,
            dropped = true,
        )
        assertTrue(dropped.selectedContainer?.tracks?.isEmpty() == true)
        assertTrue(dropped.selectedMixDetail?.tracks?.isEmpty() == true)
        assertTrue(dropped.inlineMixPreview?.tracks?.isEmpty() == true)
        assertTrue(dropped.searchResults?.localTracks?.isEmpty() == true)
        assertTrue(dropped.queueTracks.isEmpty())
    }

    @Test
    fun connectControllerForwardsNewTransferCallbacksAndPreservesRevisionsAcrossRecreation() = runTest(testDispatcher) {
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = backgroundScope,
            playbackBridge = NoOpPlaybackBridge(),
            ioDispatcher = testDispatcher,
            mainDispatcher = testDispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        controller.attachCore(core)
        val listener = core.capturedTransferListener
        assertNotNull(listener)

        val collected = mutableListOf<ConnectControllerEvent>()
        val collectJob = launch {
            controller.events.collect { collected.add(it) }
        }
        advanceUntilIdle()

        val acqEvent = FfiAcquireAndPlayEvent(
            requestId = "req-1",
            artist = "Daft Punk",
            title = "Instant Crush",
            recordingMbid = null,
            stage = FfiAcquireAndPlayStage.Indexing,
        )
        val autoEvent = FfiAutoDownloadEvent.Searching(
            batchId = "batch-42",
            query = "Daft Punk Discovery",
            backendCount = 2u,
        )
        val revs = FfiDomainRevisions(
            library = 4uL,
            playlists = 2uL,
            curation = 9uL,
            mixes = 1uL,
            discovery = 3uL,
            settings = 1uL,
            notifications = 0uL,
        )

        listener!!.onAcquireAndPlay(acqEvent)
        listener.onAutoDownload(autoEvent)
        listener.onRevisionsSync("epoch-1", revs)
        listener.onEventsLagged(5uL)
        advanceUntilIdle()

        assertTrue(collected.any { it is ConnectControllerEvent.AcquireAndPlay && it.event == acqEvent })
        assertTrue(collected.any { it is ConnectControllerEvent.AutoDownload && it.event == autoEvent })
        assertTrue(collected.any { it is ConnectControllerEvent.TransferEventsLagged && it.skipped == 5uL })
        assertEquals("epoch-1", controller.lastRevisionsSync.value?.serverEpoch)
        assertEquals(revs, controller.lastRevisionsSync.value?.revisions)
        assertTrue(controller.pendingDomainRefreshEpoch.value > 0L)

        collectJob.cancel()
        controller.detachAndDisconnect(core)
    }

    @Test
    fun appUiStateResolvesOwnedTracksAlbumsAndDeduplicatesActiveTransferCounts() {
        val match = sampleOnlineTrack()
        val key = acquireTrackKey(match)
        val onlineAlbum = sampleOnlineAlbum()
        val localAlbum = FfiAlbum(
            id = "local-alb-1",
            name = "Discovery",
            artistId = "art-1",
            artistName = "Daft Punk",
            year = 2001L,
            genre = "Electronic",
            songCount = 14L,
            durationSecs = 3600L,
            coverArtId = "local-alb-1",
            starred = false,
            createdAt = null,
            updatedAt = 1L,
            libraryKey = onlineAlbum.libraryKey,
        )
        val activeGroup = FfiTransferGroup(
            groupId = "g1",
            batchId = "batch-shared",
            isAlbum = false,
            title = "Discovery",
            artist = "Daft Punk",
            section = FfiTransferSection.IN_PROGRESS,
            note = FfiTransferNote.Downloading(50u),
            percent = 50u,
            items = listOf(
                FfiTransferItem(
                    id = "item-1",
                    item = "01.flac",
                    source = "peer",
                    backend = "slskd",
                    batchId = "batch-shared",
                    batchLabel = "Discovery",
                    title = "One More Time",
                    artist = "Daft Punk",
                    state = FfiTransferState.DOWNLOADING,
                    progress = 50.0,
                    speedBps = 1024.0,
                    sizeBytes = 1000uL,
                    transferredBytes = 500uL,
                    error = null,
                    skipReason = null,
                    candidateCount = null,
                    canCancel = true,
                    needsAttention = false,
                    isActive = true,
                    isWaiting = false,
                ),
            ),
            activeCount = 1u,
            needsAttentionCount = 0u,
            completedCount = 0u,
            keptItem = null,
            importSent = false,
            lossyService = null,
            main = null,
            menu = emptyList(),
            opensDetails = true,
            details = noTransferDetails,
            removable = emptyList(),
            stillDownloading = 0u,
        )
        val state = AppUiState(
            albums = listOf(localAlbum),
            ownedRemoteTrackIds = mapOf(key to "local-song-99"),
            albumDownloadStates = mapOf(
                albumDownloadKey(onlineAlbum) to AlbumDownloadState.InFlight(
                    batchId = "batch-shared",
                    albumTitle = "Discovery",
                    artist = "Daft Punk",
                    albumId = onlineAlbum.id,
                ),
            ),
            transferSnapshot = FfiTransferSnapshot(
                connected = true,
                items = activeGroup.items,
                groups = listOf(activeGroup),
                history = emptyList(),
                activeCount = 1u,
                needsAttentionCount = 0u,
            ),
        )

        assertEquals("local-song-99", state.catalog.songId(match))
        assertEquals(CatalogSlot.Ready, state.catalog.of(match))
        // Tracked album batch already in transferSnapshot must not double-count activeTransfersCount
        assertEquals(1, state.activeTransfersCount)
        assertEquals(1, state.activeAcquisitionsCount)

        // Once nothing of it is on its way, the album of the library counts.
        assertEquals(CatalogSlot.Getting(), state.catalog.of(onlineAlbum))
        assertEquals(CatalogSlot.Ready, state.copy(albumDownloadStates = emptyMap()).catalog.of(onlineAlbum))
    }

    @Test
    fun downloadOptionsKnowWhatTheAutomaticSearchFound() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = MainViewModel(app)
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        vm.signIn()

        val album = sampleOnlineAlbum()
        val candidate = FfiAcquireChoiceCandidate(
            source = "peer_a",
            groupId = "grp-1",
            title = "Discovery",
            artist = "Daft Punk",
            backend = "slskd",
            itemCount = 10u,
            expectedCount = 14u,
            totalSize = 250_000_000uL,
            quality = "FLAC",
            score = 0.65,
            rawItemsJson = listOf("""{"id":"01.flac","backend":"slskd","source":"peer_a"}"""),
        )
        val incomplete = FfiManualReason.IncompleteAlbum(found = 10u, expected = 14u)
        vm.updateUiStateForTest { st ->
            st.copy(
                albumDownloadStates = mapOf(
                    albumDownloadKey(album) to AlbumDownloadState.NeedsManualChoice(
                        searchId = "s-1",
                        candidates = listOf(candidate),
                        reason = incomplete,
                        request = AlbumDownloadState.InFlight(
                            batchId = "b-1", albumTitle = "Discovery", artist = "Daft Punk", albumId = album.id,
                        ),
                    ),
                ),
            )
        }
        vm.downloadRemoteAlbum(album)
        advanceUntilIdle()
        val shown = vm.sourcePicks.shown.value
        assertEquals(incomplete, shown?.of?.reason)
        val page = core.picks.opened.single()
        assertEquals(FfiPickTarget.Album(album.id, "Discovery", "Daft Punk"), page.target)
        assertEquals("s-1", page.found?.searchId)
        assertEquals(listOf(candidate), page.found?.candidates)

        // Its button says that the songs are on their way once they all are.
        page.answers(pickView(), allQueued)
        advanceUntilIdle()
        assertNull(vm.sourcePicks.shown.value)
        val state = vm.uiState.value.albumDownloadStates[albumDownloadKey(album)]
        assertEquals(setOf("t1", "t2", "t3"), (state as AlbumDownloadState.InFlight).trackedTransferKeys)
    }

    @Test
    fun downloadOptionsNeedAConnection() = runTest(testDispatcher) {
        val vm = MainViewModel(ApplicationProvider.getApplicationContext<Application>())
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        vm.signIn()
        vm.openDownloadOptions(sampleOnlineAlbum())
        assertNotNull(vm.sourcePicks.shown.value)

        vm.toggleOfflineOnly().join()
        try {
            advanceUntilIdle()
            assertNull(vm.sourcePicks.shown.value)
            assertTrue(core.picks.opened.single().isClosed)
            vm.openDownloadOptions(sampleOnlineAlbum())
            assertNull(vm.sourcePicks.shown.value)
            assertEquals("Offline Only is on. Turn it off to download.", vm.uiState.value.notice?.message)
        } finally {
            // It is saved, and every test reads the same preferences.
            vm.toggleOfflineOnly().join()
        }
    }

    @Test
    fun crossDeviceAcquireAndPlayEventsNeverHijackPlaybackOrOpenPicker() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = MainViewModel(app)
        val track = sampleTrack(id = "remote-song-1", title = "Veridis Quo", artist = "Daft Punk")
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = mapOf(track.id to track))
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher

        // 1. Cross-device Acquiring / NeedsManualChoice / Failed must be ignored completely
        vm.onAcquireAndPlayEvent(
            FfiAcquireAndPlayEvent(
                requestId = "web-req-1",
                artist = "Daft Punk",
                title = "Veridis Quo",
                recordingMbid = null,
                stage = FfiAcquireAndPlayStage.NeedsManualChoice(
                    searchId = "web-search-1",
                    results = listOf(
                        FfiAcquireChoiceCandidate(
                            source = "peer_web",
                            groupId = "g1",
                            title = "Veridis Quo",
                            artist = "Daft Punk",
                            backend = "slskd",
                            itemCount = 1u,
                            expectedCount = 1u,
                            totalSize = 30_000_000uL,
                            quality = "FLAC",
                            score = 0.8,
                            rawItemsJson = listOf("""{"id":"vq.flac"}"""),
                        ),
                    ),
                    bestScore = 0.8,
                    threshold = 0.9,
                ),
            ),
        )
        assertNull(vm.sourcePicks.shown.value)
        assertTrue(vm.uiState.value.trackAcquireStates.isEmpty())

        vm.onAcquireAndPlayEvent(
            FfiAcquireAndPlayEvent(
                requestId = "web-req-2",
                artist = "Daft Punk",
                title = "Veridis Quo",
                recordingMbid = null,
                stage = FfiAcquireAndPlayStage.Failed(
                    code = "timeout", message = "Backend timeout", problem = FfiTransferProblem.TOOK_TOO_LONG,
                ),
            ),
        )
        assertNull(vm.uiState.value.notice)
        assertTrue(vm.uiState.value.trackAcquireStates.isEmpty())

        // 2. Cross-device Ready silently syncs ownership without showing a toast or playing
        vm.onAcquireAndPlayEvent(
            FfiAcquireAndPlayEvent(
                requestId = "web-req-3",
                artist = "Daft Punk",
                title = "Veridis Quo",
                recordingMbid = null,
                stage = FfiAcquireAndPlayStage.Ready(
                    navidromeSongId = track.id,
                    codec = "FLAC",
                    isLossy = false,
                    alreadyOwned = false,
                    backendId = "slskd",
                ),
            ),
        )
        advanceUntilIdle()
        assertTrue(vm.uiState.value.ownedRemoteTrackIds.containsValue(track.id))
        assertNull(vm.uiState.value.notice)
        assertNull(vm.sourcePicks.shown.value)
    }

    @Test
    fun theTransfersSayWhatBecomesOfARequest() = runTest(testDispatcher) {
        val vm = MainViewModel(ApplicationProvider.getApplicationContext<Application>())
        vm.coreClientProvider = { ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) }
        vm.ioDispatcher = testDispatcher

        fun song(job: String?, files: Set<String> = emptySet()) = TrackAcquireState.InFlight(
            jobId = job, trackedTransferKeys = files, artist = "Daft Punk", title = "Aerodynamic", startedAtMs = 1_000L,
            plays = null,
        )
        fun album(batch: String) = AlbumDownloadState.InFlight(
            batchId = batch, albumTitle = "Homework", artist = "Daft Punk", albumId = batch, startedAtMs = 1_000L,
        )
        val ends = listOf("coming", "stopped", "match", "lost")
        vm.updateUiStateForTest { state ->
            state.copy(
                trackAcquireStates = ends.associateWith(::song) + ("picked" to song(null, setOf("picked.flac"))),
                albumDownloadStates = ends.associateWith(::album),
            )
        }
        val files = mapOf(
            "coming" to FfiStanding.Getting(63u),
            "picked.flac" to FfiStanding.Getting(47u),
            "stopped" to FfiStanding.Free,
            "match" to FfiStanding.NeedsMatch,
            "lost" to FfiStanding.Failed(FfiTransferProblem.SOURCE_OFFLINE),
        )
        val picked = transferItem("picked.flac")
        vm.reconcileAcquisitionsFromTransferSnapshot(
            transferList(requests = files).copy(items = listOf(picked)),
            nowMs = 5_000L,
        )
        val after = vm.uiState.value
        assertTrue((after.trackAcquireStates["coming"] as TrackAcquireState.InFlight).hasFiles)
        assertTrue("a file that was picked by hand", (after.trackAcquireStates["picked"] as TrackAcquireState.InFlight).hasFiles)
        assertTrue((after.albumDownloadStates["coming"] as AlbumDownloadState.InFlight).hasFiles)
        // It can be asked for again.
        assertNull(after.trackAcquireStates["stopped"])
        assertNull(after.albumDownloadStates["stopped"])
        for ((end, why) in listOf("match" to "Needs a match", "lost" to "The source went offline")) {
            assertEquals(why, (after.trackAcquireStates[end] as TrackAcquireState.Failed).message)
            assertEquals(why, (after.albumDownloadStates[end] as AlbumDownloadState.Failed).message)
        }

        // What the list no longer has is given up after a while.
        vm.reconcileAcquisitionsFromTransferSnapshot(transferList(), nowMs = 25_000L)
        assertNull(vm.uiState.value.trackAcquireStates["picked"])
        assertTrue((vm.uiState.value.albumDownloadStates["coming"] as AlbumDownloadState.InFlight).isSettled)
    }

    private fun transferItem(item: String) = FfiTransferItem(
        id = item, item = item, source = "peer", backend = "slskd", batchId = null, batchLabel = null, title = "Track",
        artist = "Daft Punk", state = FfiTransferState.DOWNLOADING, progress = 47.0, speedBps = 0.0, sizeBytes = 1000uL,
        transferredBytes = 0uL, error = null, skipReason = null, candidateCount = null, canCancel = true,
        needsAttention = false, isActive = true, isWaiting = false,
    )

    @Test
    fun autoDownloadEventsBufferAndReplayOnceBatchIdArrives() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = MainViewModel(app)
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        vm.signIn()

        val album = sampleOnlineAlbum()
        val key = albumDownloadKey(album)
        val candidate = FfiAcquireChoiceCandidate(
            source = "peer_early",
            groupId = "g-early",
            title = "Discovery",
            artist = "Daft Punk",
            backend = "slskd",
            itemCount = 14u,
            expectedCount = 14u,
            totalSize = 350_000_000uL,
            quality = "FLAC",
            score = 0.72,
            rawItemsJson = listOf("""{"id":"01.flac","backend":"slskd","source":"peer_early"}"""),
        )

        // WS events arrive BEFORE HTTP downloadRemoteAlbum returns batchId
        vm.onAutoDownloadEvent(
            FfiAutoDownloadEvent.Searching(batchId = "batch-race", query = "Daft Punk Discovery", backendCount = 2u),
            nowMs = 10_000L,
        )
        vm.onAutoDownloadEvent(
            FfiAutoDownloadEvent.FallbackToManual(
                batchId = "batch-race",
                searchId = "search-race",
                results = listOf(candidate),
                bestScore = 0.72,
                threshold = 0.85,
                reason = FfiManualReason.NoConfidentMatch,
            ),
            nowMs = 10_500L,
        )
        assertNull(vm.sourcePicks.shown.value)

        // Now HTTP returns batchId and attaches it to the InFlight album entry
        vm.updateUiStateForTest { st ->
            st.copy(
                albumDownloadStates = mapOf(
                    key to AlbumDownloadState.InFlight(
                        batchId = "batch-race",
                        albumTitle = album.title,
                        artist = album.artist,
                        albumId = album.id,
                    ),
                ),
            )
        }
        vm.replayBufferedAutoDownloadEvents("batch-race", nowMs = 11_000L)

        assertTrue(vm.uiState.value.albumDownloadStates[key] is AlbumDownloadState.NeedsManualChoice)
        assertEquals(FfiManualReason.NoConfidentMatch, vm.sourcePicks.shown.value?.of?.reason)
        assertEquals(listOf(candidate), core.picks.opened.single().found?.candidates)
    }

    @Test
    fun dropAndRefreshLibrarySnapshotPruneStaleInLibraryOwnership() = runTest(testDispatcher) {
        val track = sampleTrack(id = "song-drop-1")
        val remoteKey = acquireTrackKey(sampleOnlineTrack())
        val stateWithOwned = AppUiState(
            ownedRemoteTrackIds = mapOf(remoteKey to track.id),
            trackAcquireStates = mapOf(remoteKey to TrackAcquireState.InLibrary(track.id)),
        )
        val afterDrop = patchTrackAcrossUiState(
            state = stateWithOwned,
            songId = track.id,
            starred = false,
            rating = null,
            kept = null,
            dropped = true,
        )
        assertFalse(afterDrop.ownedRemoteTrackIds.containsKey(remoteKey))
        assertFalse(afterDrop.trackAcquireStates.containsKey(remoteKey))

        // refreshLibrarySnapshot also prunes stale InLibrary tracks missing from SQLite
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = MainViewModel(app)
        val emptyCore = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { emptyCore }
        vm.ioDispatcher = testDispatcher
        vm.updateUiStateForTest { st ->
            st.copy(
                config = PersistedAppConfig(
                    serverUrl = "https://soulbeet.example",
                    authKind = StoredAuthKind.COOKIE,
                    authToken = "tok",
                    username = "doc",
                    deviceId = "dev-1",
                    deviceName = "Pixel",
                    offlineOnly = false,
                ),
                ownedRemoteTrackIds = mapOf(remoteKey to "deleted-song-id"),
                trackAcquireStates = mapOf(remoteKey to TrackAcquireState.InLibrary("deleted-song-id")),
            )
        }
        vm.refreshLibrarySnapshot(refreshTracks = false)
        advanceUntilIdle()
        assertFalse(vm.uiState.value.ownedRemoteTrackIds.containsKey(remoteKey))
        assertFalse(vm.uiState.value.trackAcquireStates.containsKey(remoteKey))
    }
}
