package org.soulbeet.app

import androidx.media3.common.Player
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.CoreEventListener
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiAutoBrowseNode
import org.soulbeet.core.FfiCachePolicy
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiLibraryStats
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiNavidromeCredentials
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxRow
import org.soulbeet.core.FfiOutboxSummary
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiRemoteAlbumDetail
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.core.FfiShareHistoryPage
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiShareTargetCheck
import org.soulbeet.core.FfiShareTracksRequest
import org.soulbeet.core.FfiShareTracksResponse
import org.soulbeet.core.FfiSoulbeetAuth
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackPage
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiVoiceMatchResult
import org.soulbeet.core.TransferEventListener
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.MediaPlaybackUiState

class ConnectRemoteControlTest {

    @Test
    fun repeatModeMappingRoundTrips() {
        assertEquals(FfiConnectRepeatMode.OFF, media3ToConnectRepeatMode(Player.REPEAT_MODE_OFF))
        assertEquals(FfiConnectRepeatMode.ALL, media3ToConnectRepeatMode(Player.REPEAT_MODE_ALL))
        assertEquals(FfiConnectRepeatMode.ONE, media3ToConnectRepeatMode(Player.REPEAT_MODE_ONE))

        assertEquals(Player.REPEAT_MODE_OFF, connectToMedia3RepeatMode(FfiConnectRepeatMode.OFF))
        assertEquals(Player.REPEAT_MODE_ALL, connectToMedia3RepeatMode(FfiConnectRepeatMode.ALL))
        assertEquals(Player.REPEAT_MODE_ONE, connectToMedia3RepeatMode(FfiConnectRepeatMode.ONE))
    }

    @Test
    fun sliceQueueWindowCapsAtMaxAroundCurrentIndex() {
        val items = (0 until 250).map { i ->
            FfiConnectQueueItem(
                songId = "song-$i",
                title = "Title $i",
                artist = "Artist $i",
                album = "Album",
                coverArtId = "art-$i",
                durationMs = 180_000uL,
            )
        }
        val windowStart = sliceQueueWindow(items, currentIndex = 0, maxItems = 100)
        assertEquals(100, windowStart.size)
        assertEquals("song-0", windowStart.first().songId)
        assertEquals("song-99", windowStart.last().songId)

        val windowMiddle = sliceQueueWindow(items, currentIndex = 120, maxItems = 100)
        assertEquals(100, windowMiddle.size)
        assertEquals("song-100", windowMiddle.first().songId)
        assertEquals("song-199", windowMiddle.last().songId)
        assertTrue(windowMiddle.any { it.songId == "song-120" })

        val windowEnd = sliceQueueWindow(items, currentIndex = 245, maxItems = 100)
        assertEquals(100, windowEnd.size)
        assertEquals("song-150", windowEnd.first().songId)
        assertEquals("song-249", windowEnd.last().songId)
    }

    @Test
    fun interpolateSnapshotPositionHandlesPlayingPausedClampingAndClockSkew() {
        val base = sampleSnapshot(
            isPlaying = false,
            positionMs = 45_000uL,
            durationMs = 180_000uL,
            updatedAtMs = 1_000_000L,
        )
        assertEquals(45_000L, interpolateSnapshotPositionMs(base, nowMs = 1_010_000L))

        val playing = base.copy(isPlaying = true)
        assertEquals(48_500L, interpolateSnapshotPositionMs(playing, nowMs = 1_003_500L))
        // Clamped to durationMs
        assertEquals(180_000L, interpolateSnapshotPositionMs(playing, nowMs = 1_500_000L))

        // Clock skew > 5s uses receivedAtWallMs anchor instead of skewed remote clock
        val skewed = playing.copy(updatedAtMs = 1_060_000L)
        assertEquals(
            47_000L,
            interpolateSnapshotPositionMs(skewed, nowMs = 1_002_000L, receivedAtWallMs = 1_000_000L),
        )
    }

    @Test
    fun hydrateConnectTracksFallsBackToQueueTracksAndMinimalStubForUnsyncedIds() = runTest {
        val localTrack = sampleTrack("song-1", "Local Song", "Local Artist")
        val core = StubCoreClient(mapOf("song-1" to localTrack))
        val fallbackQueue = listOf(
            FfiConnectQueueItem(
                songId = "song-2",
                title = "Remote Track",
                artist = "Remote Artist",
                album = "Remote Album",
                coverArtId = "cov-2",
                durationMs = 215_000uL,
            ),
        )
        val snap = sampleSnapshot(
            songId = "song-3",
            title = "Active Remote",
            artist = "Snap Artist",
            album = "Snap Album",
            coverArtId = "cov-3",
            durationMs = 190_000uL,
            isPendingDiscovery = true,
        )

        val hydrated = hydrateConnectTracks(
            core = core,
            songIds = listOf("song-1", "song-2", "song-3", "song-4"),
            fallbackItems = fallbackQueue,
            fallbackActiveSnapshot = snap,
            activeSongId = "song-3",
            activeIndex = 2,
            activeIsPendingDiscovery = true,
        )

        assertEquals(4, hydrated.size)
        assertEquals("Local Song", hydrated[0].title)
        assertEquals("Remote Track", hydrated[1].title)
        assertEquals("Remote Artist", hydrated[1].artistName)
        assertEquals("cov-2", hydrated[1].coverArtId)
        assertEquals(215L, hydrated[1].durationSecs)

        assertEquals("Active Remote", hydrated[2].title)
        assertEquals("cov-3", hydrated[2].coverArtId)
        assertTrue(hydrated[2].isDiscovery)

        // Unknown ID still builds a streamable stub instead of dropping
        assertEquals("song-4", hydrated[3].id)
        assertEquals("song-4", hydrated[3].coverArtId)
    }

    @Test
    fun buildSnapshotWindows600TrackQueueWithAccurateOffsetsAndRowMapping() {
        val ids = (0 until 600).map { "song-$it" }
        val items = ids.mapIndexed { i, id ->
            FfiConnectQueueItem(
                songId = id,
                title = "Title $i",
                artist = "Artist $i",
                album = "Album",
                coverArtId = "art-$i",
                durationMs = 180_000uL,
            )
        }

        // Near the tail of a 600-track queue (index 550 > 500)
        val pbTail = MediaPlaybackUiState(
            currentTrackId = "song-550",
            title = "Title 550",
            artist = "Artist 550",
            album = "Album",
            coverArtId = "art-550",
            isPlaying = true,
            positionMs = 12_000L,
            durationMs = 180_000L,
            queueTrackIds = ids,
            currentIndex = 550,
        )
        val tailSnap = buildPlaybackSnapshotFromState(
            pb = pbTail,
            positionMs = 12_000L,
            bridgeQueueItems = items,
            volume = 0.75f,
            muted = false,
            shuffle = false,
            repeatMode = FfiConnectRepeatMode.OFF,
            nowMs = 1_000_000L,
        )

        assertEquals(500, tailSnap.queueSongIds.size)
        assertEquals(100u, tailSnap.queueWindowStart)
        assertEquals(450u, tailSnap.queueIndex)
        assertEquals("song-100", tailSnap.queueSongIds.first())
        assertEquals("song-599", tailSnap.queueSongIds.last())
        assertEquals("song-550", tailSnap.queueSongIds[tailSnap.queueIndex.toInt()])
        assertEquals(550, trueQueueIndex(tailSnap))

        assertEquals(100, tailSnap.queueTracks.size)
        assertEquals(500u, tailSnap.queueTracksOffset)
        assertEquals("song-500", tailSnap.queueTracks.first().songId)
        assertEquals("song-599", tailSnap.queueTracks.last().songId)
        assertEquals(50, activeRemoteQueueRow(tailSnap))
        assertEquals("song-550", tailSnap.queueTracks[50].songId)
        assertEquals(500u, remoteQueueIndexForRow(tailSnap, 0))
        assertEquals(550u, remoteQueueIndexForRow(tailSnap, 50))
        assertEquals(575u, remoteQueueIndexForRow(tailSnap, 75))

        // Verify AppUiState mirrors the windowed remote queue & highlights row 50
        val remoteDevice = FfiConnectDevice("desk-1", "Studio PC", FfiDevicePlatform.DESKTOP, true, 100L, tailSnap)
        val uiState = AppUiState(
            connectState = FfiConnectState(
                connected = true,
                devices = listOf(remoteDevice),
                activeDeviceId = "desk-1",
                snapshots = mapOf("desk-1" to tailSnap),
            ),
            controlledDeviceId = "desk-1",
        )
        assertEquals(50, uiState.effectivePlayback.currentIndex)
        assertEquals(100, uiState.effectivePlayback.queueTrackIds.size)
        assertEquals("song-550", uiState.effectivePlayback.queueTrackIds[50])

        // Middle of a 600-track queue (index 300)
        val midSnap = buildPlaybackSnapshotFromState(
            pb = pbTail.copy(currentTrackId = "song-300", currentIndex = 300),
            positionMs = 0L,
            bridgeQueueItems = items,
            volume = 0.5f,
            muted = false,
            shuffle = false,
            repeatMode = FfiConnectRepeatMode.OFF,
            nowMs = 1_000_000L,
        )
        assertEquals(100u, midSnap.queueWindowStart)
        assertEquals(200u, midSnap.queueIndex)
        assertEquals(300, trueQueueIndex(midSnap))
        assertEquals(280u, midSnap.queueTracksOffset)
        assertEquals(20, activeRemoteQueueRow(midSnap))
        assertEquals("song-300", midSnap.queueTracks[20].songId)
        assertEquals(285u, remoteQueueIndexForRow(midSnap, 5))

        // Small queue (<= 500 and <= 100) keeps zero offsets
        val smallSnap = buildPlaybackSnapshotFromState(
            pb = pbTail.copy(
                currentTrackId = "song-12",
                queueTrackIds = ids.take(50),
                currentIndex = 12,
            ),
            positionMs = 0L,
            bridgeQueueItems = items.take(50),
            volume = 0.5f,
            muted = false,
            shuffle = false,
            repeatMode = FfiConnectRepeatMode.OFF,
            nowMs = 1_000_000L,
        )
        assertEquals(0u, smallSnap.queueWindowStart)
        assertEquals(12u, smallSnap.queueIndex)
        assertEquals(0u, smallSnap.queueTracksOffset)
        assertEquals(12, activeRemoteQueueRow(smallSnap))
        assertEquals(12u, remoteQueueIndexForRow(smallSnap, 12))

        // Out-of-bounds active row returns null (and -1 in effectivePlayback)
        val outOfWindow = tailSnap.copy(queueTracksOffset = 0u)
        assertNull(activeRemoteQueueRow(outOfWindow))
        val outOfWindowUi = uiState.copy(
            connectState = uiState.connectState!!.copy(snapshots = mapOf("desk-1" to outOfWindow)),
        )
        assertEquals(-1, outOfWindowUi.effectivePlayback.currentIndex)
    }

    @Test
    fun transferPlaybackPositionInterpolatesUsingTimestampsAndClamps() {
        val playingMs = sampleSnapshot(
            isPlaying = true,
            positionMs = 30_000uL,
            durationMs = 180_000uL,
            updatedAtMs = 2_000_000L,
        )
        assertEquals(34_200L, computeTransferStartPositionMs(playingMs, nowMs = 2_004_200L))
        // Clamps to durationMs
        assertEquals(180_000L, computeTransferStartPositionMs(playingMs, nowMs = 2_500_000L))

        // Falls back to updatedAtUnix when updatedAtMs is 0
        val playingUnixOnly = playingMs.copy(updatedAtMs = 0L, updatedAtUnix = 2_000L)
        assertEquals(33_000L, computeTransferStartPositionMs(playingUnixOnly, nowMs = 2_003_000L))

        // Paused snapshot does not advance, still clamps to durationMs
        val paused = playingMs.copy(isPlaying = false, positionMs = 200_000uL)
        assertEquals(180_000L, computeTransferStartPositionMs(paused, nowMs = 2_010_000L))
    }

    @Test
    fun effectiveRemoteVolumeSanitizesNaNAndInfiniteValues() {
        fun stateWithVolume(snapVolume: Float, optimisticVolume: Float? = null): AppUiState {
            val snap = sampleSnapshot(volume = snapVolume)
            val dev = FfiConnectDevice("desk-1", "Studio PC", FfiDevicePlatform.DESKTOP, true, 100L, snap)
            return AppUiState(
                connectState = FfiConnectState(
                    connected = true,
                    devices = listOf(dev),
                    activeDeviceId = "desk-1",
                    snapshots = mapOf("desk-1" to snap),
                ),
                controlledDeviceId = "desk-1",
                optimisticRemoteVolume = optimisticVolume,
            )
        }

        assertEquals(1.0f, stateWithVolume(Float.NaN).effectiveRemoteVolume, 0.0001f)
        assertEquals(1.0f, stateWithVolume(Float.POSITIVE_INFINITY).effectiveRemoteVolume, 0.0001f)
        assertEquals(1.0f, stateWithVolume(Float.NEGATIVE_INFINITY).effectiveRemoteVolume, 0.0001f)
        assertEquals(1.0f, stateWithVolume(1.5f).effectiveRemoteVolume, 0.0001f)
        assertEquals(0.0f, stateWithVolume(-0.3f).effectiveRemoteVolume, 0.0001f)
        assertEquals(0.42f, stateWithVolume(0.42f).effectiveRemoteVolume, 0.0001f)
        assertEquals(0.42f, stateWithVolume(0.42f, optimisticVolume = Float.NaN).effectiveRemoteVolume, 0.0001f)
        assertEquals(0.65f, stateWithVolume(Float.NaN, optimisticVolume = 0.65f).effectiveRemoteVolume, 0.0001f)
    }

    @Test
    fun resolveLocalPlaybackPositionPreservesZeroWhenBridgeConnected() {
        assertEquals(
            0L,
            resolveLocalPlaybackPositionMs(
                bridgeConnected = true,
                bridgePositionMs = 0L,
                repositoryPositionMs = 45_000L,
            ),
        )
        assertEquals(
            12_500L,
            resolveLocalPlaybackPositionMs(
                bridgeConnected = true,
                bridgePositionMs = 12_500L,
                repositoryPositionMs = 45_000L,
            ),
        )
        assertEquals(
            45_000L,
            resolveLocalPlaybackPositionMs(
                bridgeConnected = false,
                bridgePositionMs = 0L,
                repositoryPositionMs = 45_000L,
            ),
        )
    }

    @Test
    fun resolveRemoteControlTargetAutoEntersAndExitsCleanly() {
        val phone = FfiConnectDevice("phone-1", "Pixel", FfiDevicePlatform.ANDROID, false, 100L, null)
        val activeSnap = sampleSnapshot(songId = "song-1", isPlaying = true)
        val desktop = FfiConnectDevice("desk-1", "Studio PC", FfiDevicePlatform.DESKTOP, true, 100L, activeSnap)
        val connectedState = FfiConnectState(
            connected = true,
            devices = listOf(phone, desktop),
            activeDeviceId = "desk-1",
            snapshots = mapOf("desk-1" to activeSnap),
        )

        // Auto-enters when desktop has an active session and phone is not playing locally
        assertEquals(
            "desk-1",
            resolveRemoteControlTarget(
                connectState = connectedState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localIsPlaying = false,
                dismissedDeviceId = null,
            ),
        )

        // Does not hijack when local ExoPlayer is actively playing
        assertNull(
            resolveRemoteControlTarget(
                connectState = connectedState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localIsPlaying = true,
                dismissedDeviceId = null,
            ),
        )

        // Respects explicit user "Use local" dismissal for the same active device
        assertNull(
            resolveRemoteControlTarget(
                connectState = connectedState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localIsPlaying = false,
                dismissedDeviceId = "desk-1",
            ),
        )

        // Clears back to local if the controlled device disconnects
        val withoutDesktop = connectedState.copy(devices = listOf(phone), activeDeviceId = null)
        assertNull(
            resolveRemoteControlTarget(
                connectState = withoutDesktop,
                selfDeviceId = "phone-1",
                currentControlledId = "desk-1",
                localIsPlaying = false,
                dismissedDeviceId = null,
            ),
        )

        // Clears back to local when WebSocket disconnects
        assertNull(
            resolveRemoteControlTarget(
                connectState = connectedState.copy(connected = false),
                selfDeviceId = "phone-1",
                currentControlledId = "desk-1",
                localIsPlaying = false,
                dismissedDeviceId = null,
            ),
        )
    }

    @Test
    fun resolveRemoteControlTargetIgnoresIdleOrEmptyActiveSiblingDevice() {
        val phone = FfiConnectDevice("phone-1", "Pixel", FfiDevicePlatform.ANDROID, false, 100L, null)
        val idleDesktop = FfiConnectDevice("desk-1", "Studio PC", FfiDevicePlatform.DESKTOP, true, 100L, null)

        // Null snapshot on active sibling -> do NOT auto-enter
        val nullSnapState = FfiConnectState(
            connected = true,
            devices = listOf(phone, idleDesktop),
            activeDeviceId = "desk-1",
            snapshots = emptyMap(),
        )
        assertNull(
            resolveRemoteControlTarget(
                connectState = nullSnapState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localIsPlaying = false,
                dismissedDeviceId = null,
            ),
        )

        // Paused snapshot with null/blank songId -> do NOT auto-enter
        val emptySnap = sampleSnapshot(songId = null, isPlaying = false)
        val emptySnapState = nullSnapState.copy(
            devices = listOf(phone, idleDesktop.copy(snapshot = emptySnap)),
            snapshots = mapOf("desk-1" to emptySnap),
        )
        assertNull(
            resolveRemoteControlTarget(
                connectState = emptySnapState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localIsPlaying = false,
                dismissedDeviceId = null,
            ),
        )

        val blankSnap = sampleSnapshot(songId = "   ", isPlaying = false)
        val blankSnapState = nullSnapState.copy(
            devices = listOf(phone, idleDesktop.copy(snapshot = blankSnap)),
            snapshots = mapOf("desk-1" to blankSnap),
        )
        assertNull(
            resolveRemoteControlTarget(
                connectState = blankSnapState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localIsPlaying = false,
                dismissedDeviceId = null,
            ),
        )

        // Paused snapshot WITH a loaded songId IS an active session -> auto-enters
        val pausedWithSong = sampleSnapshot(songId = "song-99", isPlaying = false)
        val pausedWithSongState = nullSnapState.copy(
            devices = listOf(phone, idleDesktop.copy(snapshot = pausedWithSong)),
            snapshots = mapOf("desk-1" to pausedWithSong),
        )
        assertEquals(
            "desk-1",
            resolveRemoteControlTarget(
                connectState = pausedWithSongState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localIsPlaying = false,
                dismissedDeviceId = null,
            ),
        )

        // Manually selected idle device stays controlled until explicitly dismissed or disconnected
        assertEquals(
            "desk-1",
            resolveRemoteControlTarget(
                connectState = nullSnapState,
                selfDeviceId = "phone-1",
                currentControlledId = "desk-1",
                localIsPlaying = false,
                dismissedDeviceId = null,
            ),
        )
    }

    private fun sampleSnapshot(
        songId: String? = "song-1",
        title: String? = "Song",
        artist: String? = "Artist",
        album: String? = "Album",
        coverArtId: String? = "art-1",
        isPlaying: Boolean = true,
        positionMs: ULong = 10_000uL,
        durationMs: ULong = 200_000uL,
        updatedAtMs: Long = 1_000_000L,
        isPendingDiscovery: Boolean = false,
        volume: Float = 0.8f,
        queueSongIds: List<String> = listOfNotNull(songId),
        queueIndex: UInt = 0u,
        queueWindowStart: UInt = 0u,
        queueTracks: List<FfiConnectQueueItem> = emptyList(),
        queueTracksOffset: UInt = 0u,
    ): FfiPlaybackSnapshot = FfiPlaybackSnapshot(
        songId = songId,
        title = title,
        artist = artist,
        album = album,
        coverArtId = coverArtId,
        isPlaying = isPlaying,
        positionMs = positionMs,
        durationMs = durationMs,
        queueSongIds = queueSongIds,
        queueIndex = queueIndex,
        queueWindowStart = queueWindowStart,
        volume = volume,
        isPendingDiscovery = isPendingDiscovery,
        updatedAtUnix = updatedAtMs / 1_000L,
        updatedAtMs = updatedAtMs,
        shuffle = false,
        repeatMode = FfiConnectRepeatMode.OFF,
        muted = false,
        queueTracks = queueTracks,
        queueTracksOffset = queueTracksOffset,
    )

    private fun sampleTrack(id: String, title: String, artist: String): FfiTrack = FfiTrack(
        id = id,
        title = title,
        artistId = "ar-1",
        artistName = artist,
        albumId = "al-1",
        albumName = "Album",
        trackNumber = 1L,
        discNumber = 1L,
        durationSecs = 180L,
        year = 2024L,
        genre = "Electronic",
        bitRate = 320L,
        suffix = "flac",
        contentType = "audio/flac",
        sizeBytes = 1_000_000L,
        coverArtId = "cov-1",
        path = null,
        starred = false,
        userRating = 0L,
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = false,
        updatedAt = 0L,
    )

    private class StubCoreClient(
        private val tracks: Map<String, FfiTrack>,
    ) : CoreClient {
        override suspend fun getTracksByIds(ids: List<String>): List<FfiTrack> =
            ids.mapNotNull { tracks[it] }

        override suspend fun getTrack(trackId: String): FfiTrack? = tracks[trackId]
        override fun close() = Unit
        override fun autoRootTabs(): List<FfiAutoBrowseNode> = emptyList()
        override suspend fun autoChildren(parentId: String): List<FfiAutoBrowseNode> = emptyList()
        override suspend fun autoChildrenWithOffline(parentId: String, offlineOnly: Boolean): List<FfiAutoBrowseNode> = emptyList()
        override suspend fun cachePolicy(): FfiCachePolicy = throw UnsupportedOperationException()
        override suspend fun cacheStats(): FfiCacheStats = throw UnsupportedOperationException()
        override suspend fun cancelDownload(id: String, source: String, backend: String?) = Unit
        override suspend fun changePassword(currentPassword: String, newPassword: String): String? = null
        override fun clearEventListener() = Unit
        override suspend fun clearNavidromeCredentials() = Unit
        override fun clearTransferListener() = Unit
        override suspend fun connectClaimActive() = Unit
        override suspend fun connectRenameDevice(name: String) = Unit
        override suspend fun connectSendCommand(targetDeviceId: String, command: FfiConnectCommand) = Unit
        override suspend fun connectState(): FfiConnectState = throw UnsupportedOperationException()
        override suspend fun connectTransferPlaybackTo(targetDeviceId: String, snapshot: FfiPlaybackSnapshot) = Unit
        override suspend fun connectTransfersWs() = Unit
        override suspend fun connectUpdateState(snapshot: FfiPlaybackSnapshot) = Unit
        override suspend fun connectWs(heartbeatIntervalSecs: ULong) = Unit
        override suspend fun coverArtLocalPath(coverArtId: String): String? = null
        override fun coverArtLocalPathSync(coverArtId: String): String? = null
        override suspend fun deadLetterOutbox(): List<FfiOutboxRow> = emptyList()
        override suspend fun deleteAlbumLocal(albumId: String): Boolean = false
        override suspend fun deletePlaylistLocal(playlistId: String): Boolean = false
        override suspend fun deleteTracksLocal(songIds: List<String>): ULong = 0uL
        override suspend fun discardTransfers(items: List<String>) = Unit
        override suspend fun disconnectTransfersWs() = Unit
        override suspend fun disconnectWs() = Unit
        override suspend fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch): String = throw UnsupportedOperationException()
        override suspend fun downloadTrack(trackId: String, profile: FfiAudioQualityProfile, pinned: Boolean, pinSource: String?): FfiDownloadOutcome = throw UnsupportedOperationException()
        override suspend fun drainOutbox(): FfiDrainReport = FfiDrainReport(0uL, 0uL, 0uL)
        override suspend fun enforceCacheBudget(): ULong = 0uL
        override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long = 0L
        override suspend fun enqueueMutationWithKey(mutation: FfiOutboxMutation, idempotencyKey: String): Long = 0L
        override suspend fun fetchBootstrap(): FfiClientBootstrap? = null
        override suspend fun fetchImportChoices(item: String): FfiMatchChoices = throw UnsupportedOperationException()
        override suspend fun getAcceptShares(): Boolean = true
        override suspend fun getAlbum(albumId: String): FfiAlbum? = null
        override suspend fun getArtist(artistId: String): FfiArtist? = null
        override suspend fun getOrFetchCoverArt(coverArtId: String, size: UInt?): String = ""
        override suspend fun getRemoteAlbum(albumId: String): FfiRemoteAlbumDetail = throw UnsupportedOperationException()
        override suspend fun getRemoteArtist(artistId: String, name: String?): FfiRemoteArtistDetail? = null
        override suspend fun getShareHistory(direction: FfiShareDirection, limit: UInt?, offset: UInt?): FfiShareHistoryPage = throw UnsupportedOperationException()
        override fun isOfflineOnly(): Boolean = false
        override suspend fun libraryStats(): FfiLibraryStats = throw UnsupportedOperationException()
        override suspend fun listAlbums(artistId: String?): List<FfiAlbum> = emptyList()
        override suspend fun listArtists(): List<FfiArtist> = emptyList()
        override suspend fun listDiscoveryTriage(pendingOnly: Boolean): List<FfiDiscoveryTrack> = emptyList()
        override suspend fun listOfflineTracks(): List<FfiDownloadOutcome> = emptyList()
        override suspend fun listPinnedTargets(): List<FfiPinState> = emptyList()
        override suspend fun listPlaylists(): List<FfiPlaylist> = emptyList()
        override suspend fun listShareRecipients(songId: String?, albumId: String?): List<FfiShareRecipient> = emptyList()
        override suspend fun listStarredTracks(): List<FfiTrack> = emptyList()
        override suspend fun listTracks(query: String?, sort: FfiTrackSort, ascending: Boolean, offlineOnly: Boolean, starredOnly: Boolean, limit: UInt, offset: UInt): FfiTrackPage = throw UnsupportedOperationException()
        override suspend fun listTracksByAlbum(albumId: String): List<FfiTrack> = emptyList()
        override suspend fun listTracksByPlaylist(playlistId: String): List<FfiTrack> = emptyList()
        override suspend fun loadPlaybackSession(): FfiPersistedPlaybackSession? = null
        override suspend fun outboxSummary(): FfiOutboxSummary = throw UnsupportedOperationException()
        override suspend fun pendingOutbox(): List<FfiOutboxRow> = emptyList()
        override suspend fun pin(target: FfiPinTarget): List<String> = emptyList()
        override suspend fun prefetchQueue(queueTrackIds: List<String>, currentIndex: UInt, profile: FfiAudioQualityProfile, isWifi: Boolean): List<String> = emptyList()
        override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice) = Unit
        override suspend fun resolvePlaybackSource(trackId: String, profile: FfiAudioQualityProfile): FfiPlaybackSource = throw UnsupportedOperationException()
        override suspend fun retryDeadLetters(): ULong = 0uL
        override suspend fun runAutoCacheRules(profile: FfiAudioQualityProfile, isWifi: Boolean): List<String> = emptyList()
        override suspend fun savePlaybackSession(session: FfiPersistedPlaybackSession) = Unit
        override suspend fun search(query: String, limit: UInt): FfiSearchResults = throw UnsupportedOperationException()
        override suspend fun searchLocal(query: String, limit: UInt): FfiSearchResults = throw UnsupportedOperationException()
        override suspend fun searchRemote(query: String, provider: String?, limit: UInt): FfiRemoteCatalogResults = throw UnsupportedOperationException()
        override suspend fun setAcceptShares(acceptShares: Boolean): Boolean = acceptShares
        override suspend fun setCachePolicy(policy: FfiCachePolicy) = Unit
        override fun setEventListener(listener: CoreEventListener) = Unit
        override fun setOfflineOnly(offlineOnly: Boolean) = Unit
        override fun setTransferListener(listener: TransferEventListener) = Unit
        override suspend fun shareTracks(request: FfiShareTracksRequest): FfiShareTracksResponse = throw UnsupportedOperationException()
        override suspend fun shutdown() = Unit
        override suspend fun syncNow(forceFull: Boolean): FfiSyncReport = throw UnsupportedOperationException()
        override suspend fun transferSnapshot(): FfiTransferSnapshot = throw UnsupportedOperationException()
        override suspend fun unpin(target: FfiPinTarget): ULong = 0uL
        override suspend fun setNavidromeCredentials(creds: FfiNavidromeCredentials) = Unit
        override suspend fun setSoulbeetAuth(auth: FfiSoulbeetAuth) = Unit
        override suspend fun voiceSearch(query: String): FfiVoiceMatchResult? = null
        override suspend fun warmCoverArtCache(maxItems: UInt, size: UInt?): UInt = 0u
        override suspend fun checkShareTarget(songId: String?, albumId: String?): FfiShareTargetCheck = throw UnsupportedOperationException()
    }
}
