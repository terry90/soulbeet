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
import kotlinx.coroutines.flow.first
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
import org.junit.After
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
            stageLabel = "Acquiring…",
            requestId = null,
            artist = "Daft Punk",
            title = "Instant Crush",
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
                    stageLabel = "Downloading 50%",
                    batchId = "batch-shared",
                    progress = 50.0,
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

        assertEquals(TrackAcquireState.InLibrary("local-song-99"), state.effectiveTrackAcquireState(match))
        // Tracked album batch already in transferSnapshot must not double-count activeTransfersCount
        assertEquals(1, state.activeTransfersCount)
        assertEquals(1, state.activeAcquisitionsCount)

        // Once album download state is cleared, local album ownership resolves to InLibrary
        val ownedState = state.copy(albumDownloadStates = emptyMap())
        assertEquals(
            AlbumDownloadState.InLibrary(albumId = "local-alb-1"),
            ownedState.effectiveAlbumDownloadState(onlineAlbum),
        )
    }

    /** Job 1, and the song of batch 1. */
    private fun listed(state: FfiTransferState?, isChecking: Boolean = false): FfiTransferSnapshot {
        val items = if (state == null) emptyList() else listOf(null to "job-1", "batch-1" to "job-2").map { (batch, id) ->
            FfiTransferItem(
                id = id, item = "$id.flac", source = "peer", backend = "slskd", batchId = batch, batchLabel = null,
                title = "Song", artist = "Someone", state = state, progress = 100.0, speedBps = 0.0,
                sizeBytes = 1uL, transferredBytes = 1uL, error = null, skipReason = null, candidateCount = null,
                canCancel = false, needsAttention = state == FfiTransferState.NEEDS_ATTENTION,
                isActive = state == FfiTransferState.ADDING, problem = null, menu = emptyList(),
                importSent = false, isChecking = isChecking, details = null,
            )
        }
        return FfiTransferSnapshot(
            connected = true, freshness = FfiFreshness.LIVE, items = items, history = emptyList(),
            activeCount = 0u, needsAttentionCount = 0u,
            groups = items.map { item ->
                FfiTransferGroup(
                    groupId = item.id, batchId = item.batchId, isAlbum = false, title = "Song", artist = "Someone",
                    section = FfiTransferSection.NEEDS_ATTENTION, notes = emptyList(), ending = null, check = null,
                    percent = 100u, items = listOf(item), activeCount = if (item.isActive) 1u else 0u,
                    needsAttentionCount = if (item.needsAttention) 1u else 0u, completedCount = 0u,
                    keptItem = null, importSent = false, lossyService = null, main = null, menu = emptyList(),
                    opensDetails = false, details = noTransferDetails, removable = emptyList(),
                )
            },
        )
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
        val track = sampleOnlineTrack()
        val album = sampleOnlineAlbum()
        val songOnItsWay = TrackAcquireState.InFlight(stageLabel = "Importing…", jobId = "job-1", title = track.title, artist = track.artist)
        val albumOnItsWay = AlbumDownloadState.InFlight(stageLabel = "Importing…", batchId = "batch-1", albumTitle = album.title, artist = album.artist, albumId = album.id)
        vm.updateUiStateForTest {
            it.copy(
                trackAcquireStates = mapOf(acquireTrackKey(track) to songOnItsWay),
                albumDownloadStates = mapOf(albumDownloadKey(album) to albumOnItsWay),
            )
        }
        fun arrives(state: FfiTransferState?, isChecking: Boolean = false) {
            val snapshot = listed(state, isChecking)
            vm.updateUiStateForTest { it.copy(transferSnapshot = snapshot) }
            vm.reconcileAcquisitionsFromTransferSnapshot(snapshot, nowMs = 5_000L)
        }

        arrives(FfiTransferState.ADDING)
        assertEquals(songOnItsWay, vm.uiState.value.effectiveTrackAcquireState(track))
        arrives(FfiTransferState.NEEDS_ATTENTION)
        assertEquals(TrackAcquireState.NeedsAttention(songOnItsWay), vm.uiState.value.effectiveTrackAcquireState(track))
        assertTrue(vm.uiState.value.effectiveAlbumDownloadState(album) is AlbumDownloadState.NeedsAttention)
        // Also while the library is looked through once more.
        for (isChecking in listOf(false, true)) {
            arrives(FfiTransferState.NEEDS_ATTENTION, isChecking)
            for (press in listOf({ vm.acquireAndPlayTrack(track) }, { vm.downloadRemoteAlbum(album) })) {
                // The stored sign-in of a new model, none, comes in while it is idle.
                vm.signIn()
                vm.updateUiStateForTest { it.copy(showTransfersSheet = false) }
                press()
                advanceUntilIdle()
                assertTrue(vm.uiState.value.showTransfersSheet)
            }
            assertEquals(emptyList<String>(), asked)
            assertTrue(vm.uiState.value.effectiveTrackAcquireState(track) is TrackAcquireState.NeedsAttention)
        }

        // They were taken off the list.
        arrives(null)
        assertNull(vm.uiState.value.effectiveTrackAcquireState(track))
        assertNull(vm.uiState.value.effectiveAlbumDownloadState(album))
        vm.signIn()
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
                remoteAlbumDetail = RemoteAlbumDetailUi(album = album, tracks = listOf(missed, other), isLoading = false),
                // The request failed when the library did not show its song.
                trackAcquireStates = mapOf(acquireTrackKey(missed) to TrackAcquireState.Failed("Try again")),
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
            assertEquals(TrackAcquireState.NeedsAttention(), vm.uiState.value.effectiveTrackAcquireState(missed))
            assertNull(vm.uiState.value.effectiveTrackAcquireState(other))
            assertEquals(AlbumDownloadState.NeedsAttention(), vm.uiState.value.effectiveAlbumDownloadState(album))
            for (press in listOf({ vm.acquireAndPlayTrack(missed) }, { vm.downloadRemoteAlbum(album) })) {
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
        vm.updateUiStateForTest { it.copy(remoteAlbumDetail = it.remoteAlbumDetail?.copy(tracks = listOf(missed))) }
        advanceUntilIdle()
        assertEquals(TrackAcquireState.Imported, vm.uiState.value.effectiveTrackAcquireState(missed))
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
            stageLabel = "Saving…", requestId = "req-1", batchId = "batch-1", artist = track.artist, title = track.title,
            recordingMbid = mbid.ifEmpty { null },
        )
        vm.updateUiStateForTest { it.copy(trackAcquireStates = mapOf(acquireTrackKey(track) to asked)) }
        val missed = FfiAcquireAndPlayStage.Failed(
            code = "index_not_found_after_scan", message = "raw words",
            problem = FfiTransferProblem.NOT_ADDED, missesInLibrary = true,
        )
        fun says(stage: FfiAcquireAndPlayStage) =
            vm.onAcquireAndPlayEvent(FfiAcquireAndPlayEvent("req-1", track.artist, track.title, mbid.ifEmpty { null }, stage))
        // The phone knows the request as its own by now.
        says(FfiAcquireAndPlayStage.Indexing)
        if (listFirst) vm.reconcileAcquisitionsFromTransferSnapshot(listed(FfiTransferState.NEEDS_ATTENTION), nowMs = 5_000L)
        says(missed)
        val shown = TrackAcquireState.NeedsAttention(asked)
        assertEquals(shown, vm.uiState.value.effectiveTrackAcquireState(track))
        advanceUntilIdle()
        vm.signIn()
        vm.acquireAndPlayTrack(track)
        advanceUntilIdle()
        assertTrue(vm.uiState.value.showTransfersSheet)
        assertEquals(shown, vm.uiState.value.effectiveTrackAcquireState(track))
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
        val asked = AlbumDownloadState.InFlight(stageLabel = "Importing…", batchId = "batch-1", albumTitle = album.title, artist = album.artist, albumId = album.id)
        fun ends(state: FfiTransferState): AlbumDownloadState? {
            val song = FfiTransferItem(
                id = "job-1", item = "a.flac", source = "peer", backend = "slskd", batchId = "batch-1", batchLabel = null,
                title = "Song", artist = "Someone", state = state, progress = 100.0, speedBps = 0.0,
                sizeBytes = 1uL, transferredBytes = 1uL, error = null, skipReason = null, candidateCount = null,
                canCancel = false, needsAttention = false, isActive = false, problem = null, menu = emptyList(),
                importSent = false, isChecking = false, details = null,
            )
            val group = FfiTransferGroup(
                groupId = "batch-1", batchId = "batch-1", isAlbum = true, title = album.title, artist = album.artist,
                section = FfiTransferSection.COMPLETED, notes = emptyList(), ending = state, check = null,
                percent = 100u, items = listOf(song), activeCount = 0u, needsAttentionCount = 0u, completedCount = 1u,
                keptItem = null, importSent = false, lossyService = null, main = null, menu = emptyList(),
                opensDetails = false, details = noTransferDetails, removable = emptyList(),
            )
            val snapshot = FfiTransferSnapshot(
                connected = true, freshness = FfiFreshness.LIVE, items = listOf(song), groups = listOf(group), history = emptyList(),
                activeCount = 0u, needsAttentionCount = 0u,
            )
            vm.updateUiStateForTest { it.copy(albumDownloadStates = mapOf(albumDownloadKey(album) to asked), transferSnapshot = snapshot) }
            vm.reconcileAcquisitionsFromTransferSnapshot(snapshot, nowMs = 5_000L)
            return vm.uiState.value.effectiveAlbumDownloadState(album)
        }
        assertEquals(AlbumDownloadState.Imported(asked), ends(FfiTransferState.IMPORTED))
        assertTrue(ends(FfiTransferState.IN_LIBRARY) is AlbumDownloadState.InLibrary)
        assertTrue(ends(FfiTransferState.ALREADY_IN_LIBRARY) is AlbumDownloadState.InLibrary)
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
                        batchId = "b-1",
                        searchId = "s-1",
                        candidates = listOf(candidate),
                        reason = incomplete,
                        albumTitle = "Discovery",
                        artist = "Daft Punk",
                        albumId = album.id,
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

        vm.toggleOfflineOnly().join()
        try {
            advanceUntilIdle()
            assertNull(vm.sourcePicks.shown.value)
            assertTrue(core.picks.opened.single().isClosed)
            vm.openDownloadOptions(sampleOnlineAlbum())
            assertNull(vm.sourcePicks.shown.value)
            assertEquals("Connect online to download", vm.uiState.value.notice?.message)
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
                    problem = FfiTransferProblem.TOOK_TOO_LONG,
                    missesInLibrary = false,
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
            vm.acquireAndPlayTrack(song)
            waitUntil { followed.isNotEmpty() }
            vm.dismissNotice()
            return followed.single()
        }

        /** A long break, and after it a list that has nothing of the song. */
        fun breakOff(job: String) {
            val moving = makeItem(job, state = FfiTransferState.DOWNLOADING, progress = 41.0, isActive = true)
            val list = FfiTransferSnapshot(
                connected = true,
                freshness = FfiFreshness.LIVE,
                items = listOf(moving),
                groups = emptyList(),
                history = emptyList(),
                activeCount = 1u,
                needsAttentionCount = 0u,
            )
            val now = System.currentTimeMillis()
            vm.reconcileAcquisitionsFromTransferSnapshot(list, now)
            assertEquals("41%", (shown() as TrackAcquireState.InFlight).stageLabel)
            for (away in listOf(60_000L, 3_600_000L)) {
                vm.reconcileAcquisitionsFromTransferSnapshot(list.copy(items = emptyList()), now + away)
                assertEquals("after $away ms", "41%", (shown() as? TrackAcquireState.InFlight)?.stageLabel)
            }
            vm.onRevisionsSync("epoch after $job", revisions)
            assertEquals("a server that started again", "41%", (shown() as? TrackAcquireState.InFlight)?.stageLabel)
            val asked = requests
            vm.acquireAndPlayTrack(song)
            runCurrent()
            assertEquals("the answer is still open", asked, requests)
        }

        val timedOut = FfiAcquireAndPlayStage.Failed("timeout", "Backend timeout", FfiTransferProblem.TOOK_TOO_LONG, false)
        assertEquals(listOf("req-1", "job-1", song.artist, song.title), ask())
        breakOff("job-1")
        tell("req-0", FfiAcquireAndPlayStage.Unconfirmed)
        assertEquals("req-1", (shown() as TrackAcquireState.InFlight).requestId)
        tell("req-1", FfiAcquireAndPlayStage.Unconfirmed)
        val why = "Couldn’t confirm. ${song.title} may be on its way. Check Transfers before you send it again."
        assertEquals(TrackAcquireState.Failed(why), shown())
        // The next list may know more of it.
        tell("req-1", FfiAcquireAndPlayStage.Acquiring("", "", null, null))
        assertEquals("job-1", (shown() as TrackAcquireState.InFlight).jobId)

        tell("req-1", FfiAcquireAndPlayStage.Ready(null, null, isLossy = false, alreadyOwned = true, backendId = null))
        assertNull(shown())
        assertEquals("Added \"${song.title}\" to your library", vm.uiState.value.notice?.message)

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
        tell("req-4", FfiAcquireAndPlayStage.Unconfirmed)
        assertEquals("req-5", ask().first())
        tell("req-4", timedOut)
        assertEquals("req-5", (shown() as TrackAcquireState.InFlight).requestId)

        val unlisted = "Navidrome scanned the library after this import and does not list the file"
        tell("req-5", FfiAcquireAndPlayStage.Failed("index_not_found_after_scan", unlisted, FfiTransferProblem.NOT_ADDED, true))
        assertEquals("req-5", (shown() as TrackAcquireState.NeedsAttention).download?.requestId)
        vm.acquireAndPlayTrack(song)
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
            val before = if (earlier == null) emptyMap() else mapOf(key to TrackAcquireState.Failed("It failed"))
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
            vm.acquireAndPlayTrack(song)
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
                running?.stageLabel, isItsOwn, state.trackAcquireStates[key], state.notice?.message,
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
        val timedOut = FfiAcquireAndPlayStage.Failed("timeout", "Backend timeout", FfiTransferProblem.TOOK_TOO_LONG, false)
        val attempts = listOf(
            makeItem("before", state = FfiTransferState.FAILED),
            makeItem("before", state = FfiTransferState.CANCELLED),
            makeItem("before", state = FfiTransferState.NEEDS_MATCH, needsAttention = true),
            makeItem("before", state = FfiTransferState.IN_LIBRARY, progress = 100.0),
            makeItem("before", state = FfiTransferState.DOWNLOADING, progress = 41.0, isActive = true),
        ).map { it.copy(title = song.title, artist = song.artist) }
        for (end in listOf(ready, choice, timedOut)) {
            val first = press(end)
            assertEquals(listOf("Acquiring…", true), first.take(2))
            for (attempt in attempts) {
                assertEquals("$end after ${attempt.state}", first, press(end, attempt))
            }
            // A server that started again takes the row away, not the request.
            val withoutRow = press(end) { vm.updateUiStateForTest { it.copy(trackAcquireStates = emptyMap()) } }
            assertEquals("$end without a row", first, withoutRow)
        }
        val added = "Added \"${song.title}\" to your library"
        val inLibrary = TrackAcquireState.InLibrary("song-1")
        assertEquals(listOf(inLibrary, added, PlaybackOrigin.NonMix, false), press(ready, attempts[0]).drop(2))
        assertEquals("its sources open", true, press(choice, attempts[0]).last())

        // An end that came before the answer of the server is the end.
        val failed = TrackAcquireState.Failed("Timed out waiting for a source. Try again.")
        val early = press(FfiAcquireAndPlayStage.Unconfirmed) { tell(timedOut) }
        assertEquals(listOf(null, false, failed), early.take(3))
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
            vm.acquireAndPlayTrack(song)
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
        val moving = makeItem("job-1", state = FfiTransferState.DOWNLOADING, progress = 41.0, isActive = true)
        vm.reconcileAcquisitionsFromTransferSnapshot(live.copy(items = listOf(moving)))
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
    fun aSongWithoutAnIdTakesOnlyATransferThatBeganAfterIt() = runTest(testDispatcher) {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))
        vm.coreClientProvider = { ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) }
        vm.ioDispatcher = testDispatcher
        val asked = TrackAcquireState.InFlight(
            stageLabel = "Acquiring…", earlierTransfers = setOf("before"), artist = "Daft Punk", title = "Track",
        )
        val own = makeItem("own", state = FfiTransferState.DOWNLOADING, progress = 7.0, isActive = true)
        vm.updateUiStateForTest { it.copy(trackAcquireStates = mapOf("song" to asked)) }
        val list = FfiTransferSnapshot(
            connected = true, freshness = FfiFreshness.LIVE, items = listOf(own.copy(item = "before", progress = 41.0), own),
            groups = emptyList(), history = emptyList(), activeCount = 2u, needsAttentionCount = 0u,
        )
        vm.reconcileAcquisitionsFromTransferSnapshot(list)
        assertEquals("7%", (vm.uiState.value.trackAcquireStates["song"] as TrackAcquireState.InFlight).stageLabel)
    }

    @Test
    fun reconcileAcquisitionsScalesProgress0To100AndHandlesCancelledNeedsMatchAndManualKeys() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = models.own(MainViewModel(app))
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher

        val tProgressKey = "trk:prog"
        val tCancelKey = "trk:cancel"
        val tNeedsMatchKey = "trk:match"
        val aProgressKey = "alb:prog"
        val aCancelKey = "alb:cancel"
        val aMatchKey = "alb:match"

        vm.updateUiStateForTest { st ->
            st.copy(
                trackAcquireStates = mapOf(
                    tProgressKey to TrackAcquireState.InFlight(
                        stageLabel = "Downloading…",
                        trackedTransferKeys = setOf("manual-file-1.flac"),
                        artist = "Daft Punk",
                        title = "Digital Love",
                        startedAtMs = 1_000L,
                    ),
                    tCancelKey to TrackAcquireState.InFlight(
                        stageLabel = "Downloading…",
                        jobId = "job-cancel",
                        artist = "Daft Punk",
                        title = "Aerodynamic",
                        startedAtMs = 1_000L,
                    ),
                    tNeedsMatchKey to TrackAcquireState.InFlight(
                        stageLabel = "Downloading…",
                        jobId = "job-match",
                        artist = "Daft Punk",
                        title = "Harder Better",
                        startedAtMs = 1_000L,
                    ),
                ),
                albumDownloadStates = mapOf(
                    aProgressKey to AlbumDownloadState.InFlight(
                        stageLabel = "Downloading…",
                        batchId = "batch-prog",
                        albumTitle = "Discovery",
                        artist = "Daft Punk",
                        albumId = "deezer:album:123",
                        startedAtMs = 1_000L,
                    ),
                    aCancelKey to AlbumDownloadState.InFlight(
                        stageLabel = "Downloading…",
                        batchId = "batch-cancel",
                        albumTitle = "Homework",
                        artist = "Daft Punk",
                        albumId = "deezer:album:124",
                        startedAtMs = 1_000L,
                    ),
                    aMatchKey to AlbumDownloadState.InFlight(
                        stageLabel = "Downloading…",
                        batchId = "batch-match",
                        albumTitle = "Human After All",
                        artist = "Daft Punk",
                        albumId = "deezer:album:125",
                        startedAtMs = 1_000L,
                    ),
                ),
            )
        }

        val progAlbumItem = makeItem(
            id = "alb-1",
            batchId = "batch-prog",
            state = FfiTransferState.DOWNLOADING,
            progress = 63.4,
            isActive = true,
        )
        val cancelAlbumItem = makeItem(
            id = "alb-2",
            batchId = "batch-cancel",
            state = FfiTransferState.CANCELLED,
            isActive = false,
        )
        val matchAlbumItem = makeItem(
            id = "alb-3",
            batchId = "batch-match",
            state = FfiTransferState.NEEDS_MATCH,
            isActive = false,
            needsAttention = true,
        )
        val snapshot = FfiTransferSnapshot(
            connected = true,
            freshness = FfiFreshness.LIVE,
            items = listOf(
                makeItem(
                    id = "t-1",
                    item = "manual-file-1.flac",
                    state = FfiTransferState.DOWNLOADING,
                    progress = 47.2,
                    isActive = true,
                ),
                makeItem(
                    id = "job-cancel",
                    state = FfiTransferState.CANCELLED,
                    isActive = false,
                ),
                makeItem(
                    id = "job-match",
                    state = FfiTransferState.NEEDS_MATCH,
                    isActive = false,
                    needsAttention = true,
                ),
                progAlbumItem,
                cancelAlbumItem,
                matchAlbumItem,
            ),
            groups = listOf(
                FfiTransferGroup(
                    groupId = "g-prog",
                    batchId = "batch-prog",
                    isAlbum = false,
                    title = "Discovery",
                    artist = "Daft Punk",
                    section = FfiTransferSection.IN_PROGRESS,
                    notes = listOf(FfiTransferNote.Downloading(63u)),
                    percent = 63u,
                    items = listOf(progAlbumItem),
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
                ),
                FfiTransferGroup(
                    groupId = "g-cancel",
                    batchId = "batch-cancel",
                    isAlbum = false,
                    title = "Homework",
                    artist = "Daft Punk",
                    section = FfiTransferSection.COMPLETED,
                    notes = emptyList(),
                    percent = 0u,
                    items = listOf(cancelAlbumItem),
                    activeCount = 0u,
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
                ),
                FfiTransferGroup(
                    groupId = "g-match",
                    batchId = "batch-match",
                    isAlbum = false,
                    title = "Human After All",
                    artist = "Daft Punk",
                    section = FfiTransferSection.NEEDS_MATCH,
                    notes = emptyList(),
                    percent = 100u,
                    items = listOf(matchAlbumItem),
                    activeCount = 0u,
                    needsAttentionCount = 1u,
                    completedCount = 0u,
                    keptItem = "alb-3",
                    importSent = false,
                    lossyService = null,
                    main = FfiTransferAction.CHOOSE_MATCH,
                    menu = emptyList(),
                    opensDetails = false,
                    details = noTransferDetails,
                    removable = emptyList(),
                    ending = null,
                    check = null,
                ),
            ),
            history = listOf("job-cancel", cancelAlbumItem.item),
            activeCount = 2u,
            needsAttentionCount = 2u,
        )

        vm.reconcileAcquisitionsFromTransferSnapshot(snapshot, nowMs = 5_000L)
        val after = vm.uiState.value

        // 0..100 progress scaling (NEVER multiplied by 100!) + manual transfer key match
        val trackProg = after.trackAcquireStates[tProgressKey] as? TrackAcquireState.InFlight
        assertEquals("47%", trackProg?.stageLabel)

        val albumProg = after.albumDownloadStates[aProgressKey] as? AlbumDownloadState.InFlight
        assertEquals("Downloading 63%", albumProg?.stageLabel)

        // CANCELLED removes InFlight so user can request again
        assertNull(after.trackAcquireStates[tCancelKey])
        assertNull(after.albumDownloadStates[aCancelKey])

        // What is left to do is on the Transfers list. Another download is not the way on.
        val waitingTrack = vm.uiState.value.trackAcquireStates[tNeedsMatchKey]
        assertEquals("job-match", (waitingTrack as? TrackAcquireState.NeedsAttention)?.download?.jobId)
        val waitingAlbum = vm.uiState.value.albumDownloadStates[aMatchKey]
        assertEquals("batch-match", (waitingAlbum as? AlbumDownloadState.NeedsAttention)?.download?.batchId)

        // While the connection is gone the share stays, named as old, and nothing counts as lost.
        fun shares() = vm.uiState.value.run {
            (trackAcquireStates[tProgressKey] as? TrackAcquireState.InFlight)?.lastUpdate to
                (albumDownloadStates[aProgressKey] as? AlbumDownloadState.InFlight)?.lastUpdate
        }
        assertEquals(null to null, shares())
        vm.reconcileAcquisitionsFromTransferSnapshot(snapshot.copy(freshness = FfiFreshness.STALE), nowMs = 6_000L)
        assertEquals(47 to 63, shares())
        vm.reconcileAcquisitionsFromTransferSnapshot(
            snapshot.copy(freshness = FfiFreshness.STALE, items = emptyList(), groups = emptyList()),
            nowMs = 500_000L,
        )
        assertEquals(47 to 63, shares())
        vm.reconcileAcquisitionsFromTransferSnapshot(snapshot, nowMs = 7_000L)
        assertEquals(null to null, shares())

        // Orphaned manual InFlight expires cleanly once absent from connected snapshot for > 20s
        vm.reconcileAcquisitionsFromTransferSnapshot(
            FfiTransferSnapshot(
                connected = true,
                freshness = FfiFreshness.LIVE,
                items = emptyList(),
                groups = emptyList(),
                history = emptyList(),
                activeCount = 0u,
                needsAttentionCount = 0u,
            ),
            nowMs = 25_000L,
        )
        assertNull(vm.uiState.value.trackAcquireStates[tProgressKey])
        assertNull(vm.uiState.value.albumDownloadStates[aProgressKey])
    }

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
                        stageLabel = "Searching…",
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

        // refreshLibrarySnapshot also prunes stale InLibrary tracks & albums missing from SQLite
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = models.own(MainViewModel(app))
        val emptyCore = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { emptyCore }
        vm.ioDispatcher = testDispatcher
        val albumKey = albumDownloadKey(sampleOnlineAlbum())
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
                albumDownloadStates = mapOf(albumKey to AlbumDownloadState.InLibrary(albumId = "deleted-alb-id")),
            )
        }
        vm.refreshLibrarySnapshot(refreshTracks = false)
        advanceUntilIdle()
        assertFalse(vm.uiState.value.ownedRemoteTrackIds.containsKey(remoteKey))
        assertFalse(vm.uiState.value.trackAcquireStates.containsKey(remoteKey))
        assertFalse(vm.uiState.value.albumDownloadStates.containsKey(albumKey))
    }

    @Test
    fun friendlyCopyStripsTechnicalJargon() {
        assertEquals("Couldn't reach the server right now. Try again.", friendlyAcquireFailureMessage("Search start HTTP 502"))
        assertEquals("Couldn't start this download right now. Try again.", friendlyAcquireFailureMessage("Queue download HTTP 500"))
        assertEquals("Couldn't start this download right now. Try again.", friendlyAcquireFailureMessage("slskd connection dropped"))
        assertEquals("Timed out waiting for a source. Try again.", friendlyAcquireFailureMessage("SocketTimeoutException"))
        assertFalse(friendlyAcquireFailureMessage("ytdlp failed").contains("ytdlp", ignoreCase = true))
    }
}
