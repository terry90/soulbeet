package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.IncomingRoute
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.ui.noTransferDetails
import org.soulbeet.core.FfiFreshness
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
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SoulbeetMediaRepository

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class AcquireAndSyncLifecycleTest {

    private val testDispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(testDispatcher)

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

    private fun makeItem(
        id: String,
        item: String = id,
        batchId: String? = null,
        state: FfiTransferState,
        progress: Double = 0.0,
        isActive: Boolean = false,
        needsAttention: Boolean = false,
    ) = FfiTransferItem(
        id = id,
        item = item,
        source = "peer",
        backend = "slskd",
        batchId = batchId,
        batchLabel = null,
        title = "Track",
        artist = "Daft Punk",
        state = state,
        progress = progress,
        speedBps = 0.0,
        sizeBytes = 1000uL,
        transferredBytes = 0uL,
        error = null,
        skipReason = null,
        candidateCount = null,
        canCancel = isActive,
        needsAttention = needsAttention,
        isActive = isActive,
        problem = null,
        menu = emptyList(),
        importSent = false,
        isChecking = false,
        details = null,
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
        override fun removeQueueItemAt(index: Int, songId: String?) = Unit
        override fun removeUpcomingTrackFromQueue(trackId: String) = Unit
        override fun bringBack(songId: String, copies: Int): Boolean = false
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
            notes = listOf(FfiTransferNote.Downloading(50u)),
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
                    problem = null,
                    menu = emptyList(),
                    importSent = false,
                    isChecking = false,
                    details = null,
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
            ending = null,
            check = null,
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
                freshness = FfiFreshness.LIVE,
                items = activeGroup.items,
                groups = listOf(activeGroup),
                history = emptyList(),
                activeCount = 1u,
                needsAttentionCount = 0u,
            ),
        )

        assertEquals("local-song-99", state.catalogStates.songId(match))
        assertEquals(CatalogSlot.Ready, state.catalogStates.of(match))
        // Tracked album batch already in transferSnapshot must not double-count activeTransfersCount
        assertEquals(1, state.activeTransfersCount)
        assertEquals(1, state.activeAcquisitionsCount)

        // Once nothing of it is on its way, the album of the library counts.
        assertEquals(CatalogSlot.Getting(), state.catalogStates.of(onlineAlbum))
        assertEquals(CatalogSlot.Ready, state.copy(albumDownloadStates = emptyMap()).catalogStates.of(onlineAlbum))
    }

    @Test
    fun whatNeedsAttentionOpensTheTransfersAndIsNotDownloadedAgain() = runTest(testDispatcher) {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        val asked = mutableListOf<String>()
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
            override suspend fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch): String {
                asked += album.title
                return "batch-2"
            }
        }
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        models.started(vm)
        val track = sampleOnlineTrack()
        val album = sampleOnlineAlbum()
        val songOnItsWay = TrackAcquireState.InFlight(jobId = "job-1", title = track.title, artist = track.artist, plays = null)
        val albumOnItsWay = AlbumDownloadState.InFlight(batchId = "batch-1", albumTitle = album.title, artist = album.artist, albumId = album.id)
        vm.updateUiStateForTest {
            it.copy(
                trackAcquireStates = mapOf(acquireTrackKey(track) to songOnItsWay),
                albumDownloadStates = mapOf(albumDownloadKey(album) to albumOnItsWay),
            )
        }
        fun arrives(standing: FfiStanding?) {
            val snapshot = transferList(requests = listOf("job-1", "batch-1").mapNotNull { id -> standing?.let { id to it } }.toMap())
            vm.updateUiStateForTest { it.copy(transferSnapshot = snapshot) }
            vm.reconcileAcquisitionsFromTransferSnapshot(snapshot, nowMs = 5_000L)
        }
        fun slots() = vm.uiState.value.catalogStates.let { listOf(it.of(track), it.of(album)) }

        arrives(FfiStanding.Getting(null))
        assertEquals(listOf(CatalogSlot.Getting(), CatalogSlot.Getting()), slots())
        for (standing in listOf(FfiStanding.NotShown, FfiStanding.NeedsMatch)) {
            arrives(standing)
            assertEquals("job-1", (vm.uiState.value.trackAcquireStates[acquireTrackKey(track)] as TrackAcquireState.NeedsAttention).request.jobId)
            val waits = CatalogSlot.InTransfers(needsAttention = true, needsMatch = standing == FfiStanding.NeedsMatch)
            for (press in listOf({ vm.getRemoteTrack(track, play = true) }, { vm.downloadRemoteAlbum(album) })) {
                vm.signIn()
                vm.updateUiStateForTest { it.copy(showTransfersSheet = false) }
                press()
                advanceUntilIdle()
                assertTrue(vm.uiState.value.showTransfersSheet)
            }
            assertEquals(emptyList<String>(), asked)
            assertEquals(listOf(waits, waits), slots())
        }
        // The library is looked through once more and has it now.
        arrives(FfiStanding.Ready)
        assertTrue(vm.uiState.value.trackAcquireStates[acquireTrackKey(track)] is TrackAcquireState.InFlight)
        arrives(FfiStanding.NotShown)

        // They were taken off the list.
        arrives(null)
        assertEquals(listOf(CatalogSlot.Get, CatalogSlot.Get), slots())
        vm.signIn()
        vm.downloadRemoteAlbum(album)
        advanceUntilIdle()
        assertEquals(listOf(album.title), asked)
    }

    @Test
    fun nothingIsAskedForWhileTheListOfTransfersIsOldAndItSaysWhy() = runTest(testDispatcher) {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        val asked = mutableListOf<String>()
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
            override suspend fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch): String {
                asked += album.title
                return "batch-2"
            }
        }
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        models.started(vm)
        val old = transferList().copy(freshness = FfiFreshness.STALE, holdsRequests = true)
        val why = ApplicationProvider.getApplicationContext<Application>().getString(R.string.search_held_no_connection)
        val album = sampleOnlineAlbum()
        for (press in listOf({ vm.getRemoteTrack(sampleOnlineTrack(), play = true) }, { vm.downloadRemoteAlbum(album) })) {
            vm.signIn()
            vm.updateUiStateForTest { it.copy(transferSnapshot = old, notice = null) }
            press()
            assertEquals(why, vm.uiState.value.notice?.message)
            advanceUntilIdle()
        }
        assertEquals(emptyMap<String, TrackAcquireState>(), vm.uiState.value.trackAcquireStates)
        assertEquals(emptyMap<String, AlbumDownloadState>(), vm.uiState.value.albumDownloadStates)
        assertEquals(emptyList<String>(), asked)

        vm.signIn()
        vm.updateUiStateForTest { it.copy(transferSnapshot = transferList()) }
        vm.downloadRemoteAlbum(album)
        advanceUntilIdle()
        assertEquals(listOf(album.title), asked)
    }

    @Test
    fun aCatalogSongThatDoesNotShowInTheLibraryIsNotDownloadedAgain() = runTest(testDispatcher) {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        val asked = mutableListOf<String>()
        var listed: FfiTransferState? = FfiTransferState.NEEDS_ATTENTION
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
            override suspend fun listedSongs(songs: List<FfiOnlineTrackMatch>) =
                songs.map { song -> listed.takeIf { song.title == "Tin Roof" } }

            override suspend fun missesSongsOf(album: FfiOnlineAlbumMatch, songs: List<FfiOnlineTrackMatch>) =
                listed == FfiTransferState.NEEDS_ATTENTION && songs.any { it.title == "Tin Roof" }

            override suspend fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch): String {
                asked += album.title
                return "batch-2"
            }
        }
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        val missed = sampleOnlineTrack().copy(title = "Tin Roof")
        val other = sampleOnlineTrack().copy(id = "deezer:track:7", title = "Night Swim")
        val album = sampleOnlineAlbum()
        advanceUntilIdle()
        vm.signIn()
        vm.updateUiStateForTest {
            it.copy(
                catalogPages = listOf(RemoteAlbumDetailUi(album = album, tracks = listOf(missed, other), isLoading = false)),
                // The request failed when the library did not show its song.
                trackAcquireStates = mapOf(
                    acquireTrackKey(missed) to TrackAcquireState.Failed(
                        "Try again",
                        TrackAcquireState.InFlight(artist = missed.artist, title = missed.title, plays = null),
                    ),
                ),
            )
        }
        advanceUntilIdle()
        // While the app dials again there is no snapshot, and the core still knows its rows.
        val connected = FfiTransferSnapshot(
            connected = true, freshness = FfiFreshness.LIVE, items = emptyList(), groups = emptyList(), history = emptyList(),
            activeCount = 0u, needsAttentionCount = 0u,
        )
        for (snapshot in listOf(null, connected, null)) {
            vm.updateUiStateForTest { it.copy(transferSnapshot = snapshot) }
            advanceUntilIdle()
            val waits = CatalogSlot.InTransfers(needsAttention = true)
            val states = vm.uiState.value.catalogStates
            assertEquals(listOf(waits, CatalogSlot.Get, waits), listOf(states.of(missed), states.of(other), states.of(album)))
            for (press in listOf({ vm.getRemoteTrack(missed, play = true) }, { vm.downloadRemoteAlbum(album) })) {
                vm.signIn()
                vm.updateUiStateForTest { it.copy(showTransfersSheet = false) }
                press()
                advanceUntilIdle()
                assertTrue(vm.uiState.value.showTransfersSheet)
            }
        }
        assertEquals(emptyList<String>(), asked)

        // A server that does not say whether the library shows it.
        listed = FfiTransferState.IMPORTED
        vm.updateUiStateForTest {
            it.copy(catalogPages = listOf(RemoteAlbumDetailUi(album = album, tracks = listOf(missed), isLoading = false)))
        }
        advanceUntilIdle()
        assertEquals(CatalogSlot.InTransfers(needsAttention = false), vm.uiState.value.catalogStates.of(missed))
    }

    @Test
    fun aMissedSongKeepsItsLinkToTheDownloadWhateverItsFileIsCalled() = assertAMissedSongKeepsItsLink(listFirst = false)

    /** The server marks the row before it answers the request, and a song with an MBID is found by it. */
    @Test
    fun aMissedSongKeepsItsLinkWhenTheListSaysItFirst() =
        assertAMissedSongKeepsItsLink(listFirst = true, mbid = "recording-1")

    private fun assertAMissedSongKeepsItsLink(listFirst: Boolean, mbid: String = "") = runTest(testDispatcher) {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        // It finds nothing by its name.
        vm.coreClientProvider = { ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) }
        vm.ioDispatcher = testDispatcher
        val track = sampleOnlineTrack(mbid = mbid)
        val asked = TrackAcquireState.InFlight(
            requestId = "req-1", batchId = "batch-1", artist = track.artist, title = track.title,
            recordingMbid = mbid.ifEmpty { null }, plays = null,
        )
        vm.updateUiStateForTest { it.copy(trackAcquireStates = mapOf(acquireTrackKey(track) to asked)) }
        val missed = FfiAcquireAndPlayStage.Failed(
            code = "index_not_found_after_scan", message = "raw words", missesInLibrary = true,
            problem = FfiTransferProblem.NOT_ADDED,
        )
        fun says(stage: FfiAcquireAndPlayStage) =
            vm.onAcquireAndPlayEvent(FfiAcquireAndPlayEvent("req-1", track.artist, track.title, mbid.ifEmpty { null }, stage))
        // The phone knows the request as its own by now.
        says(FfiAcquireAndPlayStage.Indexing)
        val list = transferList(requests = mapOf("batch-1" to FfiStanding.NotShown))
        vm.updateUiStateForTest { it.copy(transferSnapshot = list) }
        if (listFirst) vm.reconcileAcquisitionsFromTransferSnapshot(list, nowMs = 5_000L)
        says(missed)
        val shown = CatalogSlot.InTransfers(needsAttention = true)
        assertEquals(shown, vm.uiState.value.catalogStates.of(track))
        assertNull(vm.uiState.value.notice)
        // The connection of the transfers may never have been there.
        models.started(vm)
        vm.signIn()
        vm.updateUiStateForTest { it.copy(transferSnapshot = null) }
        vm.getRemoteTrack(track, play = true)
        advanceUntilIdle()
        assertTrue(vm.uiState.value.showTransfersSheet)
        assertEquals(shown, vm.uiState.value.catalogStates.of(track))
    }

    @Test
    fun aSharedSongThatDoesNotShowInTheLibraryIsNotDownloadedAgain() = runTest(testDispatcher) {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        var listed = FfiTransferState.NEEDS_ATTENTION
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
            override suspend fun listedSongs(songs: List<FfiOnlineTrackMatch>) =
                songs.map { song -> listed.takeIf { song.title == "Tin Roof" && song.artist == "Fen" } }
        }
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        models.started(vm)
        val shared = ResolvedShareUrlUi.Track(
            platform = "deezer", sourceUrl = "https://deezer.example/track/7", artist = "Fen", title = "Tin Roof",
        )
        val answers = listOf(FfiTransferState.NEEDS_ATTENTION, FfiTransferState.NEEDS_MATCH, FfiTransferState.IMPORTED)
        for (answer in answers) {
            listed = answer
            for (press in listOf(vm::addSharedTrackToLibrary, vm::playSharedTrackNow)) {
                // Without a connection the window opens and asks nothing.
                vm.signIn()
                vm.updateUiStateForTest { it.copy(config = it.config.copy(offlineOnly = true)) }
                vm.handleIncomingRoute(IncomingRoute.SharedText(shared.sourceUrl))
                advanceUntilIdle()
                assertTrue(vm.shareCaptureState.value.isOpen)
                vm.signIn()
                vm.updateUiStateForTest { it.copy(showTransfersSheet = false) }
                press(shared)
                advanceUntilIdle()
                assertTrue("$answer", vm.uiState.value.showTransfersSheet)
                assertFalse(vm.shareCaptureState.value.isOpen)
                assertEquals(emptyMap<String, TrackAcquireState>(), vm.uiState.value.trackAcquireStates)
                assertNull(vm.uiState.value.notice)
            }
        }
        // Another song is fetched.
        vm.signIn()
        vm.updateUiStateForTest { it.copy(showTransfersSheet = false) }
        vm.playSharedTrackNow(shared.copy(title = "Night Swim"))
        advanceUntilIdle()
        assertFalse(vm.uiState.value.showTransfersSheet)
        assertEquals(1, vm.uiState.value.trackAcquireStates.size)
    }

    @Test
    fun anAlbumThatIsOnlyImportedIsNotInTheLibrary() {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        val album = sampleOnlineAlbum()
        val asked = AlbumDownloadState.InFlight(batchId = "batch-1", albumTitle = album.title, artist = album.artist, albumId = album.id)
        fun ends(standing: FfiStanding): CatalogSlot {
            val snapshot = transferList(requests = mapOf("batch-1" to standing))
            vm.updateUiStateForTest { it.copy(albumDownloadStates = mapOf(albumDownloadKey(album) to asked), transferSnapshot = snapshot) }
            vm.reconcileAcquisitionsFromTransferSnapshot(snapshot, nowMs = 5_000L)
            return vm.uiState.value.catalogStates.of(album)
        }
        assertEquals(CatalogSlot.InTransfers(needsAttention = false), ends(FfiStanding.Imported))
        assertEquals(CatalogSlot.Ready, ends(FfiStanding.Ready))
    }

    @Test
    fun downloadOptionsKnowWhatTheAutomaticSearchFound() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = models.own(MainViewModel(app))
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
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        models.started(vm)
        // Every test reads the same preferences, so offline mode is not saved.
        vm.setOfflineOnlyPrefAction = {}
        vm.signIn()
        vm.openDownloadOptions(sampleOnlineAlbum())
        assertNotNull(vm.sourcePicks.shown.value)

        vm.setOfflineOnly(true).join()
        try {
            advanceUntilIdle()
            assertNull(vm.sourcePicks.shown.value)
            assertTrue(core.picks.opened.single().isClosed)
            vm.openDownloadOptions(sampleOnlineAlbum())
            assertNull(vm.sourcePicks.shown.value)
            assertEquals("Offline only is on. Go online first.", vm.uiState.value.notice?.message)
        } finally {
            SoulbeetMediaRepository.shared.setOfflineOnly(false)
        }
    }

    @Test
    fun crossDeviceAcquireAndPlayEventsNeverHijackPlaybackOrOpenPicker() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = models.own(MainViewModel(app))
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
                    code = "timeout",
                    message = "Backend timeout",
                    missesInLibrary = false,
                    problem = FfiTransferProblem.TOOK_TOO_LONG,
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
    fun aSongWhoseEndWasMissedIsAskedForAndStartsNothingByItself() = runTest(testDispatcher) {
        val followed = mutableListOf<List<String>>()
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
            override suspend fun followRequest(requestId: String, jobId: String, artist: String, title: String) {
                followed += listOf(requestId, jobId, artist, title)
            }
        }
        var requests = 0
        val server = Interceptor { chain ->
            requests += 1
            val started = """{"request_id":"req-$requests",
                "status":{"kind":"started","job_id":"job-$requests","backend_ids":[]}}"""
            Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(200).message("OK")
                .body(started.toResponseBody("application/json".toMediaType())).build()
        }
        val api = SoulbeetApiClient(OkHttpClient.Builder().addInterceptor(server).build())
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>(), api))
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        models.started(vm)
        val song = sampleOnlineTrack()
        val key = acquireTrackKey(song)
        val revisions = FfiDomainRevisions(0uL, 0uL, 0uL, 0uL, 0uL, 0uL, 0uL)
        vm.signIn()
        vm.onRevisionsSync("epoch", revisions)
        fun shown() = vm.uiState.value.trackAcquireStates[key]
        fun tell(request: String, stage: FfiAcquireAndPlayStage) {
            vm.onAcquireAndPlayEvent(FfiAcquireAndPlayEvent(request, song.artist, song.title, null, stage))
            runCurrent()
        }
        // Answers and signing out come from a thread of their own.
        fun waitUntil(isDone: () -> Boolean) = repeat(1_000) {
            runCurrent()
            if (!isDone()) Thread.sleep(5)
        }
        fun ask(): List<String> {
            followed.clear()
            vm.getRemoteTrack(song, play = true)
            waitUntil { followed.isNotEmpty() }
            vm.dismissNotice()
            return followed.single()
        }

        /** A long break, and after it a list that has nothing of the song. */
        fun breakOff(job: String) {
            val list = transferList(requests = mapOf(job to FfiStanding.Getting(41u)))
            val now = System.currentTimeMillis()
            fun isRunning() = shown() is TrackAcquireState.InFlight
            vm.reconcileAcquisitionsFromTransferSnapshot(list, now)
            for (away in listOf(60_000L, 3_600_000L)) {
                vm.reconcileAcquisitionsFromTransferSnapshot(transferList(lists = 2u), now + away)
                assertTrue("after $away ms", isRunning())
            }
            vm.onRevisionsSync("epoch after $job", revisions)
            assertTrue("a server that started again", isRunning())
            val asked = requests
            vm.getRemoteTrack(song, play = true)
            runCurrent()
            assertEquals("the answer is still open", asked, requests)
        }

        val timedOut = FfiAcquireAndPlayStage.Failed("timeout", "Backend timeout", false, FfiTransferProblem.TOOK_TOO_LONG)
        assertEquals(listOf("req-1", "job-1", song.artist, song.title), ask())
        breakOff("job-1")
        tell("req-0", FfiAcquireAndPlayStage.Unconfirmed)
        assertEquals("req-1", (shown() as TrackAcquireState.InFlight).requestId)
        tell("req-1", FfiAcquireAndPlayStage.Unconfirmed)
        val why = "Couldn’t confirm. ${song.title} may be on its way. Check Transfers before you send it again."
        assertEquals(why, vm.uiState.value.notice?.message)
        assertTrue((shown() as TrackAcquireState.NeedsAttention).request.isUnconfirmed)
        val asked = requests
        vm.getRemoteTrack(song, play = true)
        runCurrent()
        assertEquals("it may still come, so it is not asked for again", asked, requests)
        assertTrue(vm.uiState.value.showTransfersSheet)
        vm.updateUiStateForTest { it.copy(showTransfersSheet = false) }
        // The next list may know more of it.
        tell("req-1", FfiAcquireAndPlayStage.Acquiring("", "", null, null))
        assertEquals("job-1", (shown() as TrackAcquireState.InFlight).jobId)

        tell("req-1", FfiAcquireAndPlayStage.Ready(null, null, isLossy = false, alreadyOwned = true, backendId = null))
        assertNull(shown())
        assertEquals("Added ${song.title} to your library", vm.uiState.value.notice?.message)

        assertEquals("req-2", ask().first())
        breakOff("job-2")
        tell("req-2", FfiAcquireAndPlayStage.NeedsManualChoice("", emptyList(), 0.0, 0.0))
        assertTrue(shown() is TrackAcquireState.NeedsManualChoice)
        assertNull("no sheet opens long after the press", vm.sourcePicks.shown.value)
        assertNull(vm.uiState.value.notice)
        vm.updateUiStateForTest { it.copy(trackAcquireStates = emptyMap()) }

        assertEquals("req-3", ask().first())
        breakOff("job-3")
        tell("req-3", timedOut)
        val failed = shown()
        assertTrue(failed is TrackAcquireState.Failed)
        assertEquals((failed as TrackAcquireState.Failed).message, vm.uiState.value.notice?.message)
        assertEquals("no row but its own", setOf(key), vm.uiState.value.trackAcquireStates.keys)

        // Asked for again, it hears nothing any more of what was asked before.
        assertEquals("req-4", ask().first())
        vm.updateUiStateForTest { it.copy(trackAcquireStates = emptyMap()) }
        assertEquals("req-5", ask().first())
        tell("req-4", timedOut)
        assertEquals("req-5", (shown() as TrackAcquireState.InFlight).requestId)

        val unlisted = "Navidrome scanned the library after this import and does not list the file"
        tell("req-5", FfiAcquireAndPlayStage.Failed("index_not_found_after_scan", unlisted, true, FfiTransferProblem.NOT_ADDED))
        assertEquals("req-5", (shown() as TrackAcquireState.NeedsAttention).request.requestId)
        vm.getRemoteTrack(song, play = true)
        assertTrue("a song that is there is not asked for again", vm.uiState.value.showTransfersSheet)
        vm.updateUiStateForTest { it.copy(trackAcquireStates = emptyMap(), showTransfersSheet = false) }

        assertEquals("req-6", ask().first())
        vm.disconnectSession()
        waitUntil { vm.uiState.value.trackAcquireStates.isEmpty() }
        vm.dismissNotice()
        tell("req-6", FfiAcquireAndPlayStage.Unconfirmed)
        tell("req-6", timedOut)
        assertTrue(vm.uiState.value.trackAcquireStates.isEmpty())
        assertNull(vm.uiState.value.notice)
    }

    /** Starts a job for every request. [number] is asked for before each answer. */
    private fun serverThatStarts(number: () -> Int): SoulbeetApiClient {
        val server = Interceptor { chain ->
            val n = number()
            val started = """{"request_id":"req-$n","status":{"kind":"started","job_id":"job-$n","backend_ids":[]}}"""
            Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(200).message("OK")
                .body(started.toResponseBody("application/json".toMediaType())).build()
        }
        return SoulbeetApiClient(OkHttpClient.Builder().addInterceptor(server).build())
    }

    /** Every request has its own number and time. */
    private fun TrackAcquireState.withoutItsRequest(): TrackAcquireState {
        fun TrackAcquireState.InFlight.bare() = copy(requestId = null, jobId = null, startedAtMs = 0L)
        return when (this) {
            is TrackAcquireState.InFlight -> bare()
            is TrackAcquireState.NeedsManualChoice -> copy(request = request.bare())
            is TrackAcquireState.NeedsAttention -> copy(request = request.bare())
            is TrackAcquireState.Failed -> copy(request = request.bare())
            is TrackAcquireState.InLibrary -> this
        }
    }

    @Test
    fun aRetryDoesWhatAFirstPressDoesWhateverIsListedOfTheAttemptBefore() = runTest(testDispatcher) {
        val track = sampleTrack(id = "song-1", title = "Instant Crush", artist = "Daft Punk")
        val stub = ConnectRemoteControlTest.StubCoreClient(tracks = mapOf(track.id to track))
        val followed = mutableListOf<String>()
        val core = object : CoreClient by stub {
            override suspend fun followRequest(requestId: String, jobId: String, artist: String, title: String) {
                followed += requestId
            }
        }
        var requests = 0
        var mayAnswer = CountDownLatch(1)
        val api = serverThatStarts {
            mayAnswer.await(10, TimeUnit.SECONDS)
            requests
        }
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>(), api))
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        val song = sampleOnlineTrack()
        val key = acquireTrackKey(song)
        val list = FfiTransferSnapshot(
            connected = true, freshness = FfiFreshness.LIVE, items = emptyList(), groups = emptyList(),
            history = emptyList(), activeCount = 0u, needsAttentionCount = 0u,
        )
        fun tell(stage: FfiAcquireAndPlayStage) {
            vm.onAcquireAndPlayEvent(FfiAcquireAndPlayEvent("req-$requests", song.artist, song.title, null, stage))
            runCurrent()
        }

        /** Everything a press says and does, with [earlier] on the list and [meanwhile] before the server answers. */
        fun press(
            end: FfiAcquireAndPlayStage,
            earlier: FfiTransferItem? = null,
            meanwhile: () -> Unit = {},
        ): List<Any?> {
            requests += 1
            mayAnswer = CountDownLatch(1)
            val before = if (earlier == null) emptyMap() else mapOf(key to TrackAcquireState.Failed("It failed", TrackAcquireState.InFlight(artist = song.artist, title = song.title, plays = null)))
            val listed = list.copy(items = listOfNotNull(earlier))
            vm.sourcePicks.clear()
            vm.dismissNotice()
            vm.signIn()
            vm.updateUiStateForTest {
                it.copy(
                    trackAcquireStates = before,
                    ownedRemoteTrackIds = emptyMap(),
                    transferSnapshot = listed,
                    playbackOrigin = PlaybackOrigin.UnknownExternal,
                )
            }
            vm.getRemoteTrack(song, play = true)
            runCurrent()
            vm.reconcileAcquisitionsFromTransferSnapshot(listed)
            meanwhile()
            mayAnswer.countDown()
            repeat(1_000) {
                runCurrent()
                if ("req-$requests" !in followed) Thread.sleep(5)
            }
            val running = vm.uiState.value.trackAcquireStates[key] as? TrackAcquireState.InFlight
            val isItsOwn = running?.requestId == "req-$requests"
            tell(end)
            val state = vm.uiState.value
            return listOf(
                running != null, isItsOwn, state.trackAcquireStates[key]?.withoutItsRequest(), state.notice?.message,
                state.playbackOrigin, vm.sourcePicks.shown.value != null,
            )
        }

        val candidate = FfiAcquireChoiceCandidate(
            source = "peer", groupId = "g1", title = song.title, artist = song.artist, backend = "slskd",
            itemCount = 1u, expectedCount = 1u, totalSize = 30_000_000uL, quality = "FLAC", score = 0.8,
            rawItemsJson = listOf("""{"id":"ic.flac"}"""),
        )
        val ready = FfiAcquireAndPlayStage.Ready("song-1", "FLAC", false, alreadyOwned = false, backendId = "slskd")
        val choice = FfiAcquireAndPlayStage.NeedsManualChoice("search-1", listOf(candidate), 0.8, 0.9)
        val timedOut = FfiAcquireAndPlayStage.Failed("timeout", "Backend timeout", false, FfiTransferProblem.TOOK_TOO_LONG)
        val attempts = listOf(
            makeItem("before", state = FfiTransferState.FAILED),
            makeItem("before", state = FfiTransferState.CANCELLED),
            makeItem("before", state = FfiTransferState.NEEDS_MATCH, needsAttention = true),
            makeItem("before", state = FfiTransferState.IN_LIBRARY, progress = 100.0),
            makeItem("before", state = FfiTransferState.DOWNLOADING, progress = 41.0, isActive = true),
        ).map { it.copy(title = song.title, artist = song.artist) }
        for (end in listOf(ready, choice, timedOut)) {
            val first = press(end)
            assertEquals(listOf(true, true), first.take(2))
            for (attempt in attempts) {
                assertEquals("$end after ${attempt.state}", first, press(end, attempt))
            }
            // A server that started again takes the row away, not the request.
            val withoutRow = press(end) { vm.updateUiStateForTest { it.copy(trackAcquireStates = emptyMap()) } }
            assertEquals("$end without a row", first, withoutRow)
        }
        val inLibrary = TrackAcquireState.InLibrary("song-1")
        assertEquals(listOf(inLibrary, "Playing ${song.title}", PlaybackOrigin.NonMix, false), press(ready, attempts[0]).drop(2))
        assertEquals("its sources open", true, press(choice, attempts[0]).last())

        // An end that came before the answer of the server is the end.
        val timeOut = "The source took too long"
        val early = press(FfiAcquireAndPlayStage.Unconfirmed) { tell(timedOut) }
        assertEquals(listOf(false, false), early.take(2))
        assertEquals(timeOut, (early[2] as TrackAcquireState.Failed).message)
    }

    @Test
    fun aRowIsFreeAgainOnceALiveListHadNothingOfItForAQuarterOfAnHour() = runTest(testDispatcher) {
        val followed = mutableListOf<String>()
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
            override suspend fun followRequest(requestId: String, jobId: String, artist: String, title: String) {
                followed += requestId
            }
        }
        var requests = 0
        val api = serverThatStarts { requests }
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>(), api))
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        val song = sampleOnlineTrack()
        val key = acquireTrackKey(song)
        val live = FfiTransferSnapshot(
            connected = true, freshness = FfiFreshness.LIVE, items = emptyList(), groups = emptyList(),
            history = emptyList(), activeCount = 0u, needsAttentionCount = 0u,
        )
        fun press() {
            requests += 1
            vm.signIn()
            vm.updateUiStateForTest { it.copy(transferSnapshot = live) }
            vm.getRemoteTrack(song, play = true)
            repeat(1_000) {
                runCurrent()
                if ("req-$requests" !in followed) Thread.sleep(5)
            }
        }
        fun request() = (vm.uiState.value.trackAcquireStates[key] as? TrackAcquireState.InFlight)?.requestId
        fun pass(ms: Long) {
            advanceTimeBy(ms)
            runCurrent()
        }
        val quarter = 15 * 60_000L
        press()
        pass(quarter - 1_000)
        assertEquals("req-1", request())

        // Without a live list nobody can know, and after a break the core asks again.
        vm.reconcileAcquisitionsFromTransferSnapshot(live.copy(freshness = FfiFreshness.STALE))
        pass(quarter)
        assertEquals("req-1", request())
        vm.reconcileAcquisitionsFromTransferSnapshot(live)
        pass(quarter - 1_000)
        assertEquals("req-1", request())
        vm.reconcileAcquisitionsFromTransferSnapshot(transferList(requests = mapOf("job-1" to FfiStanding.Getting(41u))))
        pass(2 * quarter)
        assertEquals("a long download", "req-1", request())

        // It is gone from a list that says nothing more.
        vm.reconcileAcquisitionsFromTransferSnapshot(live)
        pass(quarter - 1_000)
        assertEquals("req-1", request())
        pass(1_001)
        assertFalse(key in vm.uiState.value.trackAcquireStates)

        press()
        assertEquals("the song can be asked for again", "req-2", request())
    }

    @Test
    fun theTransfersSayWhatBecomesOfARequest() = runTest(testDispatcher) {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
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
        val why = "The source went offline"
        assertEquals(why, (after.trackAcquireStates["lost"] as TrackAcquireState.Failed).message)
        assertEquals(why, (after.albumDownloadStates["lost"] as AlbumDownloadState.Failed).message)
        // What is left to do is on the Transfers list. Another download is not the way on.
        assertEquals("match", (after.trackAcquireStates["match"] as TrackAcquireState.NeedsAttention).request.jobId)
        assertTrue((after.albumDownloadStates["match"] as AlbumDownloadState.InFlight).isSettled)

        // What the list no longer has is given up after a while.
        vm.reconcileAcquisitionsFromTransferSnapshot(transferList(), nowMs = 25_000L)
        assertNull(vm.uiState.value.trackAcquireStates["picked"])
        assertTrue((vm.uiState.value.albumDownloadStates["coming"] as AlbumDownloadState.InFlight).isSettled)
    }

    private fun transferItem(item: String) = FfiTransferItem(
        id = item, item = item, source = "peer", backend = "slskd", batchId = null, batchLabel = null, title = "Track",
        artist = "Daft Punk", state = FfiTransferState.DOWNLOADING, progress = 47.0, speedBps = 0.0, sizeBytes = 1000uL,
        transferredBytes = 0uL, error = null, skipReason = null, candidateCount = null, canCancel = true,
        needsAttention = false, isActive = true, problem = null, menu = emptyList(), importSent = false,
        isChecking = false, details = null,
    )

    @Test
    fun autoDownloadEventsBufferAndReplayOnceBatchIdArrives() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = models.own(MainViewModel(app))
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
        val vm = models.own(MainViewModel(app))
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
