package org.soulbeet.app

import androidx.media3.common.Player
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiMoveReceipt
import org.soulbeet.media.PlaybackContinuation
import org.soulbeet.core.CatalogArtistListener
import org.soulbeet.core.CatalogSearchListener
import org.soulbeet.core.CoreEventListener
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiAutoBrowseNode
import org.soulbeet.core.FfiCachePolicy
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiClipAnswer
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiDiscardReply
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiActiveDiscoveryPlay
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiDiscoveryMixSettings
import org.soulbeet.core.FfiDiscoveryPlay
import org.soulbeet.core.FfiDownloadRefusal
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessRequest
import org.soulbeet.core.FfiEndlessResponse
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessState
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.core.FfiEndlessTrack
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportRefusal
import org.soulbeet.core.FfiLibraryPreferences
import org.soulbeet.core.FfiLibraryStats
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiNavidromeCredentials
import org.soulbeet.core.FfiNotificationListPage
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxRow
import org.soulbeet.core.FfiOutboxSummary
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPickFound
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiRefusedDecision
import org.soulbeet.core.FfiRemoteAlbumDetail
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiMemberAccess
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberPlayer
import org.soulbeet.core.FfiShareBatchDetail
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
import org.soulbeet.core.FfiTransferState
import org.soulbeet.core.FfiVoiceMatchResult
import org.soulbeet.core.LibraryImportsListener
import org.soulbeet.core.SourcePickHandle
import org.soulbeet.core.SourcePickListener
import org.soulbeet.core.TransferEventListener
import org.soulbeet.core.arrivingMusicStartsAtMs
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.QueueTrackMeta
import org.soulbeet.media.SoulbeetMediaRepository

@OptIn(ExperimentalCoroutinesApi::class)
class ConnectRemoteControlTest {
    @Test
    fun selectingRepeatedSongPreservesItsPositionAfterFilteringDownloads() {
        val a = sampleTrack("a", "One", "Artist")
        val b = sampleTrack("b", "Two", "Artist")
        val queue = listOf(a, b, a)
        assertEquals(2, playableQueueIndex(queue, 2, null))
        assertEquals(1, playableQueueIndex(queue, 2, setOf("a")))
        assertNull(playableQueueIndex(queue, 1, setOf("a")))
        assertNull(playableQueueIndex(queue, 3, null))
    }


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
    fun incomingPlaybackSyncsMissingSongsOnceBeforeMedia3ResolvesRepeatedIds() = runTest {
        val core = StubCoreClient(
            tracks = mapOf("a" to sampleTrack("a", "One", "Artist")),
            remoteTracks = mapOf("b" to sampleTrack("b", "Two", "Artist")),
        )
        val hydrated = hydrateConnectTracks(
            core = core,
            songIds = listOf("a", "b", "b"),
            fallbackItems = emptyList(),
            syncMissingForPlayback = { true },
        )
        assertEquals(listOf("b"), core.syncedSongIds)
        assertEquals(listOf("One", "Two", "Two"), hydrated.map { it.title })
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
            activePlay = FfiActiveDiscoveryPlay(
                "play", "song-550", "row", 100L, "https://music.test", "user", 2L, true, 11_000uL, false,
            ),
            title = "Title 550",
            artist = "Artist 550",
            album = "Album",
            coverArtId = "art-550",
            isPlaying = true,
            positionMs = 12_000L,
            durationMs = 180_000L,
            queueTrackIds = ids,
            queueTrackMetas = ids.mapIndexed { i, id -> QueueTrackMeta(id, isEndless = i == 551) },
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

        assertEquals(pbTail.activePlay, tailSnap.activePlay)
        assertEquals(500, tailSnap.queueSongIds.size)
        assertEquals(500, tailSnap.queueEndless.size)
        assertFalse(tailSnap.queueEndless[450])
        assertTrue(tailSnap.queueEndless[451])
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
        val withTracks = uiState.copy(remoteQueueTracks = tailSnap.queueTracks.map {
            sampleTrack(it.songId, it.title, it.artist)
        })
        assertFalse(withTracks.effectiveQueueEntries[50].isEndless)
        assertTrue(withTracks.effectiveQueueEntries[51].isEndless)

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
        fun startsAt(sent: FfiPlaybackSnapshot, nowMs: Long, moveId: String? = null) =
            arrivingMusicStartsAtMs(sent, moveId, nowMs).toLong()
        assertEquals(34_200L, startsAt(playingMs, 2_004_200L))
        assertEquals("paused before it was sent, whatever the clocks say", 30_000L, startsAt(playingMs, 2_034_200L, "m1"))
        // Clamps to durationMs
        assertEquals(180_000L, startsAt(playingMs, 2_500_000L))

        // Falls back to updatedAtUnix when updatedAtMs is 0
        val playingUnixOnly = playingMs.copy(updatedAtMs = 0L, updatedAtUnix = 2_000L)
        assertEquals(33_000L, startsAt(playingUnixOnly, 2_003_000L))

        // Paused snapshot does not advance, still clamps to durationMs
        val paused = playingMs.copy(isPlaying = false, positionMs = 200_000uL)
        assertEquals(180_000L, startsAt(paused, 2_010_000L))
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
                localPlayback = MediaPlaybackUiState(),
                dismissedDeviceId = null,
            ),
        )

        // Does not hijack when local ExoPlayer is actively playing
        assertNull(
            resolveRemoteControlTarget(
                connectState = connectedState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localPlayback = MediaPlaybackUiState(isPlaying = true),
                dismissedDeviceId = null,
            ),
        )

        // Respects explicit user "Use local" dismissal for the same active device
        assertNull(
            resolveRemoteControlTarget(
                connectState = connectedState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localPlayback = MediaPlaybackUiState(),
                dismissedDeviceId = "desk-1",
            ),
        )

        // A break of either connection ends no control. The phone waits for the device.
        val withoutDesktop = connectedState.copy(devices = listOf(phone), activeDeviceId = null)
        val breaks = listOf(null, connectedState.copy(connected = false), withoutDesktop, connectedState.copy(devices = emptyList()))
        for (state in breaks) {
            for (automatic in listOf(true, false)) {
                assertEquals(
                    "desk-1",
                    resolveRemoteControlTarget(
                        connectState = state,
                        selfDeviceId = "phone-1",
                        currentControlledId = "desk-1",
                        localPlayback = MediaPlaybackUiState(),
                        dismissedDeviceId = null,
                        automaticRemote = automatic,
                    ),
                )
            }
        }
    }

    @Test
    fun webPlaybackWaitsForAnEmptyPhoneAndNeverReplacesALocalSession() {
        val playing = sampleSnapshot(songId = "web-track")
        val web = FfiConnectDevice("web", "PC", FfiDevicePlatform.WEB, true, 100L, playing)
        val online = FfiConnectState(true, listOf(web), web.deviceId, mapOf("web" to playing))
        val paused = online.copy(snapshots = mapOf("web" to playing.copy(isPlaying = false)))
        val phone = MediaPlaybackUiState(
            currentTrackId = "local",
            queueTrackIds = listOf("local", "next"),
            positionMs = 42_000L,
        )
        val empty = MediaPlaybackUiState()
        fun optedIn(local: MediaPlaybackUiState?, state: FfiConnectState = online, dismissed: String? = null) =
            resolveRemoteControlTarget(state, "phone", null, local, dismissed, followPlayingDevice = true)
        assertEquals("web", optedIn(phone))
        assertNull(optedIn(phone, paused))
        assertNull(optedIn(phone, dismissed = "web"))
        assertNull(optedIn(null))
        assertNull(optedIn(phone.copy(isPlaying = true)))
        assertNull(optedIn(phone.copy(playWhenReady = true)))
        assertNull(optedIn(phone.copy(isBuffering = true)))
        for (local in listOf(
            null, phone, empty.copy(queueTrackIds = phone.queueTrackIds),
            empty.copy(currentTrackId = "local"), empty.copy(playWhenReady = true),
            empty.copy(isBuffering = true), empty.copy(isPlaying = true),
        )) {
            for (state in listOf(online, paused)) {
                assertNull(resolveRemoteControlTarget(state, "phone", null, local, null))
                assertNull(resolveRemoteControlTarget(state, "phone", "web", local, null, automaticRemote = true))
            }
        }
        assertEquals("web", resolveRemoteControlTarget(online, "phone", null, empty, null))
        assertNull(resolveRemoteControlTarget(paused, "phone", null, empty, null))
        // Pausing from the phone keeps the remote play button available.
        assertEquals("web", resolveRemoteControlTarget(paused, "phone", "web", empty, null, automaticRemote = true))
        assertEquals("web", resolveRemoteControlTarget(paused, "phone", "web", phone, null))
        assertNull(resolveRemoteControlTarget(online.copy(activeDeviceId = "phone"), "phone", "web", empty, null, true))
        // The music moves on to the TV, and the TV has not answered yet.
        fun tvSays(settled: Boolean?, isPlaying: Boolean = true): FfiConnectState {
            val receipt = settled?.let { FfiMoveReceipt("m1", it) }
            val held = online.snapshots.getValue("web").copy(isPlaying = isPlaying, receipt = receipt)
            val tv = FfiConnectDevice("tv", "Living room", FfiDevicePlatform.ANDROID, true, 1L, held)
            return paused.copy(devices = paused.devices + tv, activeDeviceId = "tv", snapshots = paused.snapshots + ("tv" to held))
        }
        fun follows(state: FfiConnectState) = resolveRemoteControlTarget(state, "phone", "web", empty, null, automaticRemote = true)
        assertEquals("web", follows(tvSays(settled = false)))
        assertEquals("tv", follows(tvSays(settled = true)))
        assertEquals("an older device says nothing about it", "tv", follows(tvSays(settled = null)))
        assertNull(follows(tvSays(settled = null, isPlaying = false)))
        assertNull(resolveRemoteControlTarget(online, "phone", null, empty, "web"))
        assertNull(resolveRemoteControlTarget(online, "", null, empty, null))
        assertNull(resolveRemoteControlTarget(online, "web", null, empty, null))
        assertNull(resolveRemoteControlTarget(online.copy(devices = emptyList()), "phone", null, empty, null))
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
                localPlayback = MediaPlaybackUiState(),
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
                localPlayback = MediaPlaybackUiState(),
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
                localPlayback = MediaPlaybackUiState(),
                dismissedDeviceId = null,
            ),
        )

        // A paused player with a loaded song must not capture the phone controls.
        val pausedWithSong = sampleSnapshot(songId = "song-99", isPlaying = false)
        val pausedWithSongState = nullSnapState.copy(
            devices = listOf(phone, idleDesktop.copy(snapshot = pausedWithSong)),
            snapshots = mapOf("desk-1" to pausedWithSong),
        )
        assertNull(
            resolveRemoteControlTarget(
                connectState = pausedWithSongState,
                selfDeviceId = "phone-1",
                currentControlledId = null,
                localPlayback = MediaPlaybackUiState(),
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
                localPlayback = MediaPlaybackUiState(),
                dismissedDeviceId = null,
            ),
        )
    }

    @Test
    fun pauseCancelsEnqueueDuringSongSyncAndWorkerAcceptsNewEditsInOrder() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = CoroutineScope(SupervisorJob() + dispatcher)
        val releaseSync = CompletableDeferred<Unit>()
        val core = StubCoreClient(
            tracks = listOf("a", "b").associateWith { sampleTrack(it, it, "Artist") },
            onSongSync = { releaseSync.await() },
        )
        val bridge = FakeConnectPlaybackBridge()
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = controllerScope,
            playbackBridge = bridge,
            mediaRepository = SoulbeetMediaRepository(),
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        try {
            controller.enqueueConnectCommand(FfiConnectCommand.EnqueueLast(List(500) { "remote-$it" }))
            controller.enqueueConnectCommand(FfiConnectCommand.EnqueueNext(listOf("b"), null))
            advanceUntilIdle()
            val firstBatch = core.syncedSongIds.toList()
            assertTrue(firstBatch.isNotEmpty())

            controller.enqueueConnectCommand(FfiConnectCommand.Pause)
            advanceUntilIdle()
            assertEquals("Pause must not wait for song sync", 1, bridge.pauseCount)
            assertTrue(bridge.enqueueCalls.isEmpty())

            releaseSync.complete(Unit)
            controller.enqueueConnectCommand(FfiConnectCommand.EnqueueNext(listOf("a", "a"), null))
            controller.enqueueConnectCommand(FfiConnectCommand.EnqueueLast(listOf("b")))
            advanceUntilIdle()
            assertEquals(firstBatch, core.syncedSongIds)
            assertEquals(listOf(listOf("a", "a"), listOf("b")), bridge.enqueueCalls)
        } finally {
            controllerScope.cancel()
        }
    }

    @Test
    fun webPresenceAndPauseKeepThePhoneQueueUntilAPausedTransferArrives() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val scope = CoroutineScope(SupervisorJob() + dispatcher)
        val phone = SoulbeetMediaRepository().apply { updateQueue(listOf("local", "next"), 1) }
        val bridge = FakeConnectPlaybackBridge()
        val ids = listOf("a", "b", "a")
        val core = StubCoreClient(tracks = ids.associateWith { sampleTrack(it, it, "Artist") })
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = scope,
            playbackBridge = bridge,
            mediaRepository = phone,
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        try {
            controller.attachCore(core)
            val listener = requireNotNull(core.capturedEventListener)
            val snapshot = sampleSnapshot(
                songId = "a", isPlaying = false, queueSongIds = ids, queueIndex = 2u,
                queueEndless = listOf(false, false, true), positionMs = 32_000uL,
            ).copy(
                activePlay = FfiActiveDiscoveryPlay(
                    "play", "a", "row", 100L, "https://music.test", "user", 2L, true, 20_000uL, false,
                ),
            )
            val pc = FfiConnectDevice("web", "PC", FfiDevicePlatform.WEB, true, 1L, snapshot)
            listener.onConnectStateChanged(FfiConnectState(true, listOf(pc), "web", mapOf("web" to snapshot)))
            listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.Pause))
            advanceUntilIdle()
            assertTrue(bridge.playQueueCalls.isEmpty())
            assertEquals(listOf("local", "next"), controller.buildLocalPlaybackSnapshot().queueSongIds)

            listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", snapshot, moveId = null)))
            advanceUntilIdle()
            val transfer = bridge.playQueueCalls.single()
            assertEquals(ids, transfer.tracks.map { it.id })
            assertEquals(2, transfer.startIndex)
            assertEquals(32_000L, transfer.startPositionMs)
            assertEquals(snapshot.queueEndless, transfer.queueEndless)
            assertEquals(snapshot.activePlay, transfer.continuation?.activePlay)
            assertFalse(transfer.autoPlay)

            val legacy = snapshot.copy(songId = null, isPendingDiscovery = true, activePlay = null)
            listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", legacy, moveId = null)))
            advanceUntilIdle()
            assertEquals(2, bridge.playQueueCalls.size)
            assertEquals(PlaybackContinuation(null, true), bridge.playQueueCalls.last().continuation)
        } finally {
            controller.detachAndDisconnect(core)
            scope.cancel()
        }
    }

    @Test
    fun aSlowConnectionCheckDoesNotHideTheTvThatJustStartedPlaying() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val stub = StubCoreClient(emptyMap())
        var result = CompletableDeferred<FfiConnectState>()
        val core = object : CoreClient by stub {
            override suspend fun connectState() = result.await()
        }
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = backgroundScope,
            playbackBridge = FakeConnectPlaybackBridge(),
            mediaRepository = SoulbeetMediaRepository(),
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        val config = PersistedAppConfig(serverUrl = "http://home", authKind = StoredAuthKind.BEARER, authToken = "t")
        controller.launchConnectWsDial(core, config)
        runCurrent()
        val tv = FfiConnectDevice("tv", "TV", FfiDevicePlatform.ANDROID, true, 1L, sampleSnapshot())
        val playing = FfiConnectState(true, listOf(tv), tv.deviceId, emptyMap())
        val listener = requireNotNull(stub.capturedEventListener)
        val offline = FfiConnectState(false, emptyList(), null, emptyMap())
        listener.onConnectStateChanged(playing)
        runCurrent()
        result.complete(offline)
        runCurrent()
        assertEquals(playing, controller.connectState.value)
        assertFalse(controller.isConnectingConnectWs.value)
        assertEquals(1, stub.published.size)

        listener.onConnectStateChanged(offline)
        result = CompletableDeferred()
        val refresh = launch { assertEquals(offline, controller.refreshConnectState(core)) }
        runCurrent()
        listener.onConnectStateChanged(offline)
        result.complete(playing)
        refresh.join()
        runCurrent()
        assertEquals(offline, controller.connectState.value)
        assertEquals(1, stub.published.size)

        assertEquals(playing, controller.refreshConnectState(core))
        runCurrent()
        assertEquals(2, stub.published.size)
    }

    @Test
    fun aDetachedListenerCannotReplaceTheNextAccountsDevicesOrCancelItsRefresh() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val old = StubCoreClient(emptyMap())
        val current = StubCoreClient(emptyMap())
        val result = CompletableDeferred<FfiConnectState>()
        val core = object : CoreClient by current {
            override suspend fun connectState() = result.await()
        }
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = backgroundScope,
            playbackBridge = FakeConnectPlaybackBridge(),
            mediaRepository = SoulbeetMediaRepository(),
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        controller.attachCore(old)
        val late = requireNotNull(old.capturedEventListener)
        controller.detachAndDisconnect(old)
        controller.attachCore(core)
        val online = FfiConnectState(true, emptyList(), null, emptyMap())
        requireNotNull(current.capturedEventListener).onConnectStateChanged(online)
        val refresh = launch { controller.refreshConnectState(core) }
        runCurrent()
        late.onConnectStateChanged(FfiConnectState(false, emptyList(), null, emptyMap()))
        assertEquals(online, controller.connectState.value)
        val tv = FfiConnectDevice("tv", "TV", FfiDevicePlatform.ANDROID, true, 1L, sampleSnapshot())
        val playing = online.copy(devices = listOf(tv), activeDeviceId = tv.deviceId)
        result.complete(playing)
        refresh.join()
        assertEquals(playing, controller.connectState.value)
        assertEquals(1, current.published.size)
    }

    @Test
    fun aSecondDisconnectWhileLookingUpThePhoneKeepsTheTransferredSongPaused() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val phone = SoulbeetMediaRepository()
        val core = StubCoreClient(mapOf("a" to sampleTrack("a", "One", "Artist")))
        val bridge = FakeConnectPlaybackBridge()
        val settings = CompletableDeferred<PersistedAppConfig>()
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = backgroundScope,
            playbackBridge = bridge,
            mediaRepository = phone,
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
            configProvider = { settings.await() },
        )
        controller.attachCore(core)
        val listener = requireNotNull(core.capturedEventListener)
        val sent = sampleSnapshot(songId = "a")
        listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", sent, "m1")))
        runCurrent()
        assertEquals(1, bridge.playQueueCalls.size)
        phone.updateActiveTrack("a", "One", "", "", null, 200_000, listOf("a"), 0, false, false, 0, false, null)
        phone.updatePlaybackStatus(false, isBuffering = true, 0, 200_000, playWhenReady = true)
        val offline = FfiConnectState(false, emptyList(), null, emptyMap())
        listener.onConnectStateChanged(offline)
        runCurrent()
        assertEquals(1, bridge.pauseCount)
        phone.updatePlaybackStatus(false, isBuffering = false, 0, 200_000, playWhenReady = false)
        val waiting = sent.copy(isPlaying = false, receipt = FfiMoveReceipt("m1", settled = false))
        val here = FfiConnectDevice("phone", "Phone", FfiDevicePlatform.ANDROID, true, 1L, waiting)
        val online = FfiConnectState(true, listOf(here), here.deviceId, emptyMap())
        listener.onConnectStateChanged(online)
        runCurrent()
        listener.onConnectStateChanged(offline)
        runCurrent()
        settings.complete(PersistedAppConfig(deviceId = here.deviceId))
        runCurrent()
        assertEquals("still disconnected", 0, bridge.playCount)
        listener.onConnectStateChanged(online)
        runCurrent()
        assertEquals("reconnected and still wanted", 1, bridge.playCount)
    }

    @Test
    fun aSongThatArrivesIsStartedOnceAndConfirmedWhenItCanBeHeard() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val scope = CoroutineScope(SupervisorJob() + dispatcher)
        val phone = SoulbeetMediaRepository()
        val bridge = FakeConnectPlaybackBridge()
        val core = StubCoreClient(tracks = listOf("a", "x").associateWith { sampleTrack(it, it, "Artist") })
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = scope,
            playbackBridge = bridge,
            mediaRepository = phone,
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        fun shows(song: String, playing: Boolean, ready: Boolean = playing) {
            phone.updateActiveTrack(song, song, "", "", null, 200_000, listOf(song), 0, false, false, 0, false, null)
            phone.updatePlaybackStatus(playing, isBuffering = false, 0, 200_000, playWhenReady = ready)
        }
        suspend fun said(): FfiMoveReceipt? {
            controller.pushPlaybackSnapshotNow()
            return core.published.last().receipt
        }
        try {
            controller.attachCore(core)
            val listener = requireNotNull(core.capturedEventListener)
            val sent = sampleSnapshot(songId = "a", isPlaying = true, queueSongIds = listOf("a"))
            val web = FfiConnectDevice("web", "PC", FfiDevicePlatform.WEB, true, 1L, null)
            listener.onConnectStateChanged(FfiConnectState(true, listOf(web), "web", emptyMap()))
            shows("x", playing = true)
            assertNull(said())

            val move = FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", sent, "m1"))
            listener.onConnectEvent(move)
            runCurrent()
            assertNull("the song from before still plays", said())
            shows("a", playing = false, ready = true)
            assertEquals(FfiMoveReceipt("m1", false), said())
            shows("a", playing = true)
            advanceTimeBy(1_000)
            assertEquals("told by itself", FfiMoveReceipt("m1", true), core.published.last().receipt)
            listener.onConnectEvent(move)
            runCurrent()
            assertEquals("the same move once more", 1, bridge.playQueueCalls.size)

            val paused = sent.copy(isPlaying = false)
            listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", paused, "m2")))
            runCurrent()
            assertFalse(bridge.playQueueCalls.last().autoPlay)
            shows("a", playing = false)
            assertEquals(FfiMoveReceipt("m2", true), said())

            controller.detachAndDisconnect(core)
            controller.attachCore(core)
            core.published.clear()
            requireNotNull(core.capturedEventListener)
                .onConnectStateChanged(FfiConnectState(true, listOf(web), "web", emptyMap()))
            assertNull("another account", said())
        } finally {
            controller.detachAndDisconnect(core)
            scope.cancel()
        }
    }

    @Test
    fun aMoveFromHereEndsWhenMusicStartsOrArrivesHereOrTheAccountLeaves() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val scope = CoroutineScope(SupervisorJob() + dispatcher)
        val phone = SoulbeetMediaRepository()
        val core = StubCoreClient(tracks = emptyMap())
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = scope,
            playbackBridge = FakeConnectPlaybackBridge(),
            mediaRepository = phone,
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        val sent = sampleSnapshot(songId = "a", isPlaying = true, queueSongIds = listOf("a"))
        try {
            controller.attachCore(core)
            val listener = requireNotNull(core.capturedEventListener)
            val kitchen = FfiConnectDevice("kitchen", "Kitchen", FfiDevicePlatform.WEB, true, 1L, sent)
            for (end in listOf<() -> Unit>(
                { phone.updatePlaybackStatus(true, isBuffering = false, 0, 200_000, playWhenReady = true) },
                { listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", sent, "m9"))) },
                { listener.onConnectEvent(FfiConnectEvent.PlaybackUpdated("kitchen", sent.copy(receipt = FfiMoveReceipt("m1", true)))) },
                { listener.onConnectStateChanged(FfiConnectState(true, listOf(kitchen), "kitchen", mapOf("kitchen" to sent.copy(receipt = FfiMoveReceipt("m1", true))))) },
                { controller.detachAndDisconnect(core) },
            )) {
                phone.updatePlaybackStatus(false, isBuffering = false, 0, 200_000, playWhenReady = false)
                runCurrent()
                controller.moves.ask(
                    DeviceMove("m1", null, MoveEnd("kitchen", "Kitchen"), "a", "a", true, 0uL, controller.moves.clock().toULong()),
                )
                runCurrent()
                assertNotNull(controller.moves.open.value)
                end()
                advanceTimeBy(MOVE_SHOWN_MS + 100)
                assertNull(controller.moves.open.value)
            }
        } finally {
            controller.detachAndDisconnect(core)
            scope.cancel()
            ControlledPlayer.show(null)
        }
    }

    @Test
    fun transferPlaybackFollowedByPauseDuringHydrationDoesNotStartPlayback() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = CoroutineScope(SupervisorJob() + dispatcher)
        val hydrationStarted = CompletableDeferred<Unit>()
        val releaseHydration = CompletableDeferred<Unit>()
        val core = StubCoreClient(
            tracks = mapOf(
                "song-1" to sampleTrack("song-1", "One", "Artist"),
                "song-2" to sampleTrack("song-2", "Two", "Artist"),
            ),
            onGetTracksByIds = {
                hydrationStarted.complete(Unit)
                releaseHydration.await()
            },
        )
        val bridge = FakeConnectPlaybackBridge()
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = controllerScope,
            playbackBridge = bridge,
            mediaRepository = SoulbeetMediaRepository(),
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        try {
            controller.attachCore(core)
            val listener = core.capturedEventListener
            assertNotNull(listener)

            val transferSnap = sampleSnapshot(
                songId = "song-1",
                isPlaying = true,
                queueSongIds = listOf("song-1", "song-2"),
                queueIndex = 0u,
            )
            listener!!.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.TransferPlayback(
                        fromDeviceId = "desk-1",
                        snapshot = transferSnap,
                        moveId = null,
                    ),
                ),
            )
            hydrationStarted.await()

            // Pause arrives while TransferPlayback is still hydrating on IO
            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.Pause,
                ),
            )
            releaseHydration.complete(Unit)
            advanceUntilIdle()

            assertTrue("Superseded TransferPlayback must not start playback", bridge.playQueueCalls.isEmpty())
            assertEquals(1, bridge.pauseCount)
        } finally {
            controller.detachAndDisconnect(core)
            controllerScope.cancel()
        }
    }

    @Test
    fun loadQueueASupersededByLoadQueueBDiscardsStaleA() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = CoroutineScope(SupervisorJob() + dispatcher)
        val aHydrationStarted = CompletableDeferred<Unit>()
        val releaseAHydration = CompletableDeferred<Unit>()
        val core = StubCoreClient(
            tracks = mapOf(
                "a-1" to sampleTrack("a-1", "Alpha", "Artist A"),
                "b-1" to sampleTrack("b-1", "Beta 1", "Artist B"),
                "b-2" to sampleTrack("b-2", "Beta 2", "Artist B"),
            ),
            onGetTracksByIds = { ids ->
                if (ids.firstOrNull() == "a-1") {
                    aHydrationStarted.complete(Unit)
                    releaseAHydration.await()
                }
            },
        )
        val bridge = FakeConnectPlaybackBridge()
        val notices = mutableListOf<String>()
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = controllerScope,
            playbackBridge = bridge,
            mediaRepository = SoulbeetMediaRepository(),
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        val eventsJob = controllerScope.launch {
            controller.events.collect { ev ->
                if (ev is ConnectControllerEvent.Notice) {
                    notices.add(ev.message)
                }
            }
        }
        try {
            controller.attachCore(core)
            val listener = core.capturedEventListener!!

            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.LoadQueue(
                        songIds = listOf("a-1"),
                        startIndex = 0u,
                        startPositionMs = 0uL,
                        autoplay = true,
                    ),
                ),
            )
            aHydrationStarted.await()

            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.LoadQueue(
                        songIds = listOf("b-1", "b-2"),
                        startIndex = 1u,
                        startPositionMs = 5_000uL,
                        autoplay = true,
                    ),
                ),
            )
            releaseAHydration.complete(Unit)
            advanceUntilIdle()

            assertEquals(1, bridge.playQueueCalls.size)
            val applied = bridge.playQueueCalls.single()
            assertEquals(listOf("b-1", "b-2"), applied.tracks.map { it.id })
            assertEquals(1, applied.startIndex)
            assertEquals(5_000L, applied.startPositionMs)
            assertEquals(emptyList<String>(), notices)
        } finally {
            eventsJob.cancel()
            controller.detachAndDisconnect(core)
            controllerScope.cancel()
        }
    }

    @Test
    fun blankIdFilteringPreservesExactTargetSongIndexAndNoticeCopy() = runTest {
        val resolved = resolveCleanedQueueAndStartIndex(
            rawIds = listOf("", "   ", "song-a", " ", "song-b", "song-c"),
            startIndex = 4,
        )
        assertEquals(listOf("song-a", "song-b", "song-c"), resolved.cleanedIds)
        assertEquals(1, resolved.resolvedStartIndex)
        assertEquals("song-b", resolved.targetSongId)

        // Duplicate IDs preserve the exact raw occurrence
        val duplicateResolved = resolveCleanedQueueAndStartIndex(
            rawIds = listOf("", "song-a", "song-b", "song-a"),
            startIndex = 3,
        )
        assertEquals(listOf("song-a", "song-b", "song-a"), duplicateResolved.cleanedIds)
        assertEquals(2, duplicateResolved.resolvedStartIndex)

        // End-to-end check via SoulbeetConnectController LoadQueue vs TransferPlayback notice copy
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = CoroutineScope(SupervisorJob() + dispatcher)
        val core = StubCoreClient(
            tracks = mapOf(
                "song-a" to sampleTrack("song-a", "A", "Artist"),
                "song-b" to sampleTrack("song-b", "B", "Artist"),
                "song-c" to sampleTrack("song-c", "C", "Artist"),
            ),
        )
        val bridge = FakeConnectPlaybackBridge()
        val notices = mutableListOf<String>()
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = controllerScope,
            playbackBridge = bridge,
            mediaRepository = SoulbeetMediaRepository(),
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        val eventsJob = controllerScope.launch {
            controller.events.collect { ev ->
                if (ev is ConnectControllerEvent.Notice) {
                    notices.add(ev.message)
                }
            }
        }
        try {
            controller.attachCore(core)
            val listener = core.capturedEventListener!!

            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.LoadQueue(
                        songIds = listOf("", "  ", "song-a", "song-b", "song-c"),
                        startIndex = 3u,
                        startPositionMs = 0uL,
                        autoplay = true,
                    ),
                ),
            )
            advanceUntilIdle()

            assertEquals(1, bridge.playQueueCalls.size)
            assertEquals(listOf("song-a", "song-b", "song-c"), bridge.playQueueCalls[0].tracks.map { it.id })
            assertEquals(1, bridge.playQueueCalls[0].startIndex)
            assertEquals("the player on the screen says it", emptyList<String>(), notices)

            val transferSnap = sampleSnapshot(
                songId = "song-c",
                isPlaying = true,
                queueSongIds = listOf("", "song-a", "song-b", "song-c", "song-a"),
                queueEndless = listOf(false, false, false, false, true),
                queueIndex = 3u,
                endless = true,
            )
            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.TransferPlayback(
                        fromDeviceId = "desk-1",
                        snapshot = transferSnap,
                        moveId = null,
                    ),
                ),
            )
            advanceUntilIdle()

            assertEquals(2, bridge.playQueueCalls.size)
            assertEquals(2, bridge.playQueueCalls[1].startIndex)
            assertEquals(listOf(false, false, false, true), bridge.playQueueCalls[1].queueEndless)
            assertEquals(listOf(true), bridge.endlessCalls)
            assertEquals("the player on the screen says it", emptyList<String>(), notices)

            // Transferring again with endless = false must explicitly disable Endless.
            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.TransferPlayback(
                        fromDeviceId = "desk-1",
                        snapshot = transferSnap.copy(endless = false),
                        moveId = null,
                    ),
                ),
            )
            advanceUntilIdle()
            assertEquals(listOf(true, false), bridge.endlessCalls)
        } finally {
            eventsJob.cancel()
            controller.detachAndDisconnect(core)
            controllerScope.cancel()
        }
    }

    @Test
    fun remoteSnapshotHydratorSkipsRehydrationWhenOnlyPositionOrTimestampChanges() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val hydratedTrack1 = sampleTrack("song-1", "Hydrated One", "Local Artist").copy(starred = true, userRating = 5L)
        val hydratedTrack2 = sampleTrack("song-2", "Hydrated Two", "Local Artist")
        val core = StubCoreClient(
            tracks = mapOf(
                "song-1" to hydratedTrack1,
                "song-2" to hydratedTrack2,
            ),
        )
        var currentControlled: String? = "desk-1"
        var remoteQueue: List<FfiTrack> = emptyList()
        var remoteDetails: FfiTrack? = null
        var immediateApplyCount = 0
        var hydratedApplyCount = 0

        val hydrator = RemoteSnapshotHydrator(
            scope = this,
            ioDispatcher = dispatcher,
            coreProvider = { core },
            isStillControlled = { it == currentControlled },
            onApplyImmediateQueue = { q ->
                immediateApplyCount++
                remoteQueue = q
            },
            onClearDetails = {
                remoteDetails = null
                remoteQueue = emptyList()
            },
            onApplyHydrated = { td, _, q ->
                hydratedApplyCount++
                remoteDetails = td
                remoteQueue = q
            },
        )

        val snap1 = sampleSnapshot(
            songId = "song-1",
            positionMs = 10_000uL,
            updatedAtMs = 1_000_000L,
            queueSongIds = listOf("song-1", "song-2"),
            queueTracks = listOf(
                FfiConnectQueueItem("song-1", "Stub One", "Stub Artist", "Album", "art-1", 180_000uL),
                FfiConnectQueueItem("song-2", "Stub Two", "Stub Artist", "Album", "art-2", 180_000uL),
            ),
        )
        assertTrue(hydrator.onSnapshotUpdate("desk-1", snap1))
        advanceUntilIdle()

        assertEquals(1, immediateApplyCount)
        assertEquals(1, hydratedApplyCount)
        assertEquals(1, core.getTracksByIdsCalls)
        assertEquals("Hydrated One", remoteQueue[0].title)
        assertTrue(remoteQueue[0].starred)
        assertEquals("Hydrated One", remoteDetails?.title)

        // 5s positionMs tick + updatedAtMs + volume change -> must NOT wipe or re-hydrate!
        val snapTick = snap1.copy(
            positionMs = 15_000uL,
            updatedAtMs = 1_005_000L,
            updatedAtUnix = 1_005L,
            volume = 0.6f,
        )
        assertFalse(hydrator.onSnapshotUpdate("desk-1", snapTick))
        advanceUntilIdle()

        assertEquals(1, immediateApplyCount)
        assertEquals(1, hydratedApplyCount)
        assertEquals(1, core.getTracksByIdsCalls)
        assertEquals("Hydrated One", remoteQueue[0].title)
        assertTrue(remoteQueue[0].starred)

        // Track change DOES trigger re-hydration
        val snapNextTrack = snapTick.copy(songId = "song-2", queueIndex = 1u)
        assertTrue(hydrator.onSnapshotUpdate("desk-1", snapNextTrack))
        advanceUntilIdle()

        assertEquals(2, immediateApplyCount)
        assertEquals(2, hydratedApplyCount)
        assertEquals(2, core.getTracksByIdsCalls)
        assertEquals("Hydrated Two", remoteDetails?.title)

        // Exiting remote control clears memoized key so re-entering hydrates again
        currentControlled = null
        hydrator.clear(clearUiState = true)
        assertTrue(remoteQueue.isEmpty())
        currentControlled = "desk-1"
        assertTrue(hydrator.onSnapshotUpdate("desk-1", snapNextTrack))
        advanceUntilIdle()
        assertEquals(3, core.getTracksByIdsCalls)
    }

    @Test
    fun whatMovesIsTheMusicOnTheScreenAndNotTheOldSongOfThePhone() {
        val remoteSnap = sampleSnapshot(
            songId = "remote-song-55",
            title = "Remote Track",
            artist = "Remote Artist",
            isPlaying = true,
            positionMs = 40_000uL,
            durationMs = 240_000uL,
            updatedAtMs = 5_000_000L,
            queueSongIds = listOf("remote-song-54", "remote-song-55", "remote-song-56"),
            queueIndex = 1u,
            queueWindowStart = 54u,
            queueTracksOffset = 50u,
        )
        val remoteSource = musicOfControlledDevice(remoteSnap, 5_000_000L, optimisticRemoteSeek = null, nowMs = 5_003_000L)
        assertEquals("remote-song-55", remoteSource.songId)
        assertEquals(43_000uL, remoteSource.positionMs)
        assertEquals(5_003_000L, remoteSource.updatedAtMs)
        assertEquals(5_003L, remoteSource.updatedAtUnix)
        assertEquals(54u, remoteSource.queueWindowStart)
        assertEquals(50u, remoteSource.queueTracksOffset)

        for (nothing in listOf(null, sampleSnapshot(songId = null, queueSongIds = emptyList()))) {
            val shown = musicOfControlledDevice(nothing, null, optimisticRemoteSeek = null, nowMs = 5_003_000L)
            assertFalse(shown.hasTransferableContent())
        }
    }

    @Test
    fun remoteSeekRangeUsesMatchingTrackLengthWhenThePlayerReportsZero() {
        val snap = sampleSnapshot(songId = "current", durationMs = 0uL)
        val dev = FfiConnectDevice("desk", "Desk", FfiDevicePlatform.DESKTOP, true, 100L, snap)
        val details = sampleTrack("current", "Track", "Artist")
        val state = AppUiState(
            connectState = FfiConnectState(true, listOf(dev), "desk", emptyMap()),
            controlledDeviceId = "desk",
            remoteTrackDetails = details,
        )
        assertEquals(180_000L, state.effectivePlayback.durationMs)
        assertEquals(0L, state.copy(remoteTrackDetails = details.copy(id = "previous")).effectivePlayback.durationMs)
        val updated = state.connectState!!.copy(snapshots = mapOf("desk" to snap.copy(durationMs = 179_500uL)))
        assertEquals(179_500L, state.copy(connectState = updated).effectivePlayback.durationMs)
    }

    @Test
    fun remoteControlCurationUpdatesOptimisticStateAndResolvesWindowedQueueIndex() {
        val snap = sampleSnapshot(
            songId = "song-550",
            isPlaying = true,
            queueSongIds = (100 until 600).map { "song-$it" },
            queueIndex = 450u,
            queueWindowStart = 100u,
            queueTracks = (500 until 600).map {
                FfiConnectQueueItem("song-$it", "Track $it", "Artist", "Album", "art-$it", 180_000uL)
            },
            queueTracksOffset = 500u,
        )
        val dev = FfiConnectDevice("desk-1", "Studio PC", FfiDevicePlatform.DESKTOP, true, 100L, snap)
        val track550 = sampleTrack("song-550", "Track 550", "Artist").copy(isDiscovery = true)
        val ui = AppUiState(
            connectState = FfiConnectState(
                connected = true,
                devices = listOf(dev),
                activeDeviceId = "desk-1",
                snapshots = mapOf("desk-1" to snap),
            ),
            controlledDeviceId = "desk-1",
            remoteTrackDetails = track550,
            remoteQueueTracks = listOf(track550),
        )

        val starred = applyOptimisticStarToRemoteState(ui, "song-550", starred = true)
        assertTrue(starred.remoteTrackDetails!!.starred)
        assertFalse(starred.remoteTrackDetails!!.isDiscovery)
        assertTrue(starred.remoteQueueTracks.single().starred)
        assertTrue(starred.effectivePlayback.isStarred)

        val rated = applyOptimisticRatingToRemoteState(starred, "song-550", rating = 4)
        assertEquals(4L, rated.remoteTrackDetails!!.userRating)
        assertEquals(4L, rated.remoteQueueTracks.single().userRating)
        assertEquals(4, rated.effectivePlayback.userRating)

        // Windowed remote queue index resolution (active row in queueTracks + wider queueSongIds)
        assertEquals(550u, findRemoteQueueIndexForTrackId(snap, "song-550"))
        assertEquals(502u, findRemoteQueueIndexForTrackId(snap, "song-502"))
        assertEquals(250u, findRemoteQueueIndexForTrackId(snap, "song-250"))
        assertNull(findRemoteQueueIndexForTrackId(snap, "non-existent"))

        // Multi-occurrence remote queue resolution returns ALL indices in descending order.
        val dupSnap = sampleSnapshot(
            songId = "dup-1",
            isPlaying = true,
            queueSongIds = listOf("a", "dup-1", "b", "dup-1", "c", "dup-1"),
            queueIndex = 1u,
            queueWindowStart = 10u,
            queueTracks = listOf(
                FfiConnectQueueItem("dup-1", "Dup", "Artist", "Album", null, 180_000uL),
                FfiConnectQueueItem("b", "B", "Artist", "Album", null, 180_000uL),
                FfiConnectQueueItem("dup-1", "Dup", "Artist", "Album", null, 180_000uL),
            ),
            queueTracksOffset = 11u,
        )
        assertEquals(
            listOf(15u, 13u, 11u),
            findAllRemoteQueueIndicesForTrackId(dupSnap, "dup-1"),
        )
        assertTrue(findAllRemoteQueueIndicesForTrackId(dupSnap, "missing").isEmpty())
    }

    @Test
    fun nowPlayingArtworkSizeFitsAllPhoneHeightsWithoutOverflow() {
        // Tall phone (remaining slot 360x380): caps cleanly at 300dp.
        assertEquals(
            300f,
            org.soulbeet.app.ui.screens.computeNowPlayingArtworkSizeDp(360f, 380f, false),
            0.01f,
        )
        // Compact 640dp phone library track (remaining slot 320x180): 180 - 12 = 168dp.
        assertEquals(
            168f,
            org.soulbeet.app.ui.screens.computeNowPlayingArtworkSizeDp(320f, 180f, false),
            0.01f,
        )
        // Compact 640dp phone Discovery Preview track (remaining slot 320x180): 180 - 36 - 12 = 132dp.
        assertEquals(
            132f,
            org.soulbeet.app.ui.screens.computeNowPlayingArtworkSizeDp(320f, 180f, true),
            0.01f,
        )
        // Extreme cramped height never produces negative artwork dimensions.
        assertEquals(
            0f,
            org.soulbeet.app.ui.screens.computeNowPlayingArtworkSizeDp(320f, 20f, true),
            0.01f,
        )
    }

    @Test
    fun connectSetEndlessCommandAndSnapshotFlagRoundTrip() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = CoroutineScope(SupervisorJob() + dispatcher)
        val bridge = FakeConnectPlaybackBridge()
        val repo = SoulbeetMediaRepository()
        repo.updateEndlessEnabled(true)
        val core = StubCoreClient(tracks = emptyMap())
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = controllerScope,
            playbackBridge = bridge,
            mediaRepository = repo,
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )

        try {
            val localSnap = controller.buildLocalPlaybackSnapshot()
            assertTrue(localSnap.endless)

            controller.attachCore(core)
            val listener = requireNotNull(core.capturedEventListener)
            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "dev-remote",
                    command = FfiConnectCommand.SetEndless(enabled = false),
                ),
            )
            advanceUntilIdle()
            assertEquals(listOf(false), bridge.endlessCalls)

            val sent = controller.sendSetEndless("dev-remote", true)
            assertTrue(sent)
            assertEquals(
                listOf("dev-remote" to FfiConnectCommand.SetEndless(enabled = true)),
                core.sentCommands,
            )

            val remoteSnap = sampleSnapshot(songId = "song-1", endless = true)
            val state = AppUiState(
                controlledDeviceId = "dev-remote",
                connectState = FfiConnectState(
                    connected = true,
                    devices = listOf(
                        FfiConnectDevice(
                            deviceId = "dev-remote",
                            name = "Desktop",
                            platform = FfiDevicePlatform.DESKTOP,
                            isActive = true,
                            lastSeenUnix = 1_000L,
                            snapshot = remoteSnap,
                        ),
                    ),
                    activeDeviceId = "dev-remote",
                    snapshots = mapOf("dev-remote" to remoteSnap),
                ),
            )
            assertTrue(state.effectiveEndlessEnabled)
            assertTrue(state.effectivePlayback.endlessEnabled)
        } finally {
            controller.detachAndDisconnect(core)
            controllerScope.cancel()
        }
    }

    @Test
    fun aQueueFromAnotherDeviceIsAnnouncedBeforeItsSongsAreFound() = runTest {
        val commands = listOf(
            FfiConnectCommand.LoadQueue(listOf("a"), 0u, 0uL, true),
            FfiConnectCommand.TransferPlayback("desk-1", sampleSnapshot(songId = "a"), null),
            FfiConnectCommand.ReplaceUpcoming(listOf("a")),
        )
        for (command in commands) {
            val dispatcher = StandardTestDispatcher(testScheduler)
            val scope = CoroutineScope(SupervisorJob() + dispatcher)
            val found = CompletableDeferred<Unit>()
            val core = StubCoreClient(
                tracks = mapOf("a" to sampleTrack("a", "A", "Artist")),
                onGetTracksByIds = { found.await() },
            )
            val phone = SoulbeetMediaRepository()
            val controller = SoulbeetConnectController(
                appContext = null,
                appScope = scope,
                playbackBridge = FakeConnectPlaybackBridge(),
                mediaRepository = phone,
                ioDispatcher = dispatcher,
                mainDispatcher = dispatcher,
                coreAwaitProvider = { core },
                coreGetProvider = { core },
            )
            try {
                controller.enqueueConnectCommand(command)
                runCurrent()
                assertTrue("$command", phone.isQueueComing.first())
                found.complete(Unit)
                advanceUntilIdle()
                assertFalse("$command", phone.isQueueComing.first())
            } finally {
                scope.cancel()
            }
        }
    }

    @Test
    fun replaceUpcomingSupersededByLoadQueueDiscardsStaleReplaceUpcoming() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = CoroutineScope(SupervisorJob() + dispatcher)
        val replaceHydrationStarted = CompletableDeferred<Unit>()
        val releaseReplaceHydration = CompletableDeferred<Unit>()
        val core = StubCoreClient(
            tracks = mapOf(
                "r-1" to sampleTrack("r-1", "Radio 1", "Artist R"),
                "r-2" to sampleTrack("r-2", "Radio 2", "Artist R"),
                "q-1" to sampleTrack("q-1", "Queue 1", "Artist Q"),
            ),
            onGetTracksByIds = { ids ->
                if (ids.firstOrNull() == "r-1") {
                    replaceHydrationStarted.complete(Unit)
                    releaseReplaceHydration.await()
                }
            },
        )
        val bridge = FakeConnectPlaybackBridge()
        val controller = SoulbeetConnectController(
            appContext = null,
            appScope = controllerScope,
            playbackBridge = bridge,
            mediaRepository = SoulbeetMediaRepository(),
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
        )
        try {
            controller.attachCore(core)
            val listener = core.capturedEventListener!!

            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.ReplaceUpcoming(songIds = listOf("r-1", "r-2")),
                ),
            )
            replaceHydrationStarted.await()

            // A newer LoadQueue arrives while ReplaceUpcoming is still hydrating on IO.
            listener.onConnectEvent(
                FfiConnectEvent.Command(
                    fromDeviceId = "desk-1",
                    command = FfiConnectCommand.LoadQueue(
                        songIds = listOf("q-1"),
                        startIndex = 0u,
                        startPositionMs = 0uL,
                        autoplay = true,
                    ),
                ),
            )
            releaseReplaceHydration.complete(Unit)
            advanceUntilIdle()

            assertTrue(
                "Superseded ReplaceUpcoming must not mutate queue after newer LoadQueue",
                bridge.replaceUpcomingCalls.isEmpty(),
            )
            assertEquals(1, bridge.playQueueCalls.size)
            assertEquals(listOf("q-1"), bridge.playQueueCalls.single().tracks.map { it.id })
        } finally {
            controller.detachAndDisconnect(core)
            controllerScope.cancel()
        }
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
        queueEndless: List<Boolean> = emptyList(),
        queueIndex: UInt = 0u,
        queueWindowStart: UInt = 0u,
        queueTracks: List<FfiConnectQueueItem> = emptyList(),
        queueTracksOffset: UInt = 0u,
        endless: Boolean = false,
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
        queueEndless = queueEndless,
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
        endless = endless,
    )

    internal data class PlayQueueCall(
        val tracks: List<FfiTrack>,
        val startIndex: Int,
        val startPositionMs: Long,
        val autoPlay: Boolean,
        val sourceLabel: String?,
        val queueEndless: List<Boolean>,
        val continuation: PlaybackContinuation?,
    )

    internal class FakeConnectPlaybackBridge : ConnectPlaybackBridge {
        override val isConnected: StateFlow<Boolean> = MutableStateFlow(true).asStateFlow()
        override val playbackPositionMs: StateFlow<Long> = MutableStateFlow(0L).asStateFlow()
        override val shuffleEnabled: StateFlow<Boolean> = MutableStateFlow(false).asStateFlow()
        override val repeatMode: StateFlow<Int> = MutableStateFlow(Player.REPEAT_MODE_OFF).asStateFlow()
        override val queueItems: StateFlow<List<FfiConnectQueueItem>> = MutableStateFlow(emptyList<FfiConnectQueueItem>()).asStateFlow()
        override val snapshotTriggerFlow: SharedFlow<Unit> = MutableSharedFlow<Unit>(extraBufferCapacity = 8).asSharedFlow()

        var playCount = 0
        var pauseCount = 0
        val playQueueCalls = mutableListOf<PlayQueueCall>()
        val enqueueCalls = mutableListOf<List<String>>()
        val replaceUpcomingCalls = mutableListOf<List<String>>()
        val endlessCalls = mutableListOf<Boolean>()
        val removals = mutableListOf<Pair<Int, String?>>()
        val upcomingRemovals = mutableListOf<String>()
        /** The songs whose places are still known. */
        var places = emptySet<String>()
        val returned = mutableListOf<Pair<String, Int>>()
        val memberActions = mutableListOf<FfiMemberAction>()

        override fun controlByMember(pb: MediaPlaybackUiState, action: FfiMemberAction, volume: (Float) -> Unit): Boolean {
            memberActions.add(action)
            if (action is FfiMemberAction.Volume) volume(action.volume)
            return true
        }
        override fun play() { playCount++ }
        override fun pause() { pauseCount++ }
        override fun togglePlayPause() = Unit
        override fun skipNext() = Unit
        override fun skipPrevious() = Unit
        override fun seekTo(positionMs: Long) = Unit
        override fun setShuffleEnabled(enabled: Boolean) = Unit
        override fun setRepeatMode(repeatMode: Int) = Unit
        override fun setEndlessEnabled(enabled: Boolean) { endlessCalls.add(enabled) }
        override fun playQueueIndex(index: Int) = Unit
        override fun removeQueueItemAt(index: Int, songId: String?) { removals.add(index to songId) }
        override fun bringBack(songId: String, copies: Int): Boolean =
            (songId in places).also { if (it) returned.add(songId to copies) }
        override fun removeUpcomingTrackFromQueue(trackId: String) { upcomingRemovals.add(trackId) }
        override fun enqueueNext(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) {
            enqueueCalls.add(tracks.map { it.id })
        }
        override fun enqueueLast(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) {
            enqueueCalls.add(tracks.map { it.id })
        }
        override fun replaceUpcoming(tracks: List<FfiTrack>, offlineIds: Set<String>, sourceLabel: String?) {
            replaceUpcomingCalls.add(tracks.map { it.id })
        }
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
        ) {
            playQueueCalls.add(
                PlayQueueCall(
                    tracks = tracks,
                    startIndex = startIndex,
                    startPositionMs = startPositionMs,
                    autoPlay = autoPlay,
                    sourceLabel = sourceLabel,
                    queueEndless = queueEndless,
                    continuation = continuation,
                ),
            )
        }
    }

    internal class StubCoreClient(
        private val tracks: Map<String, FfiTrack>,
        private val onGetTracksByIds: (suspend (List<String>) -> Unit)? = null,
        private val remoteTracks: Map<String, FfiTrack> = emptyMap(),
        private val onSongSync: (suspend () -> Unit)? = null,
    ) : CoreClient {
        val picks = FakeSourcePicks()

        /** The sources the server found for what waits, by its job. */
        val waitingFound = mutableMapOf<String, FfiPickFound>()
        val askedOfWaiting = mutableListOf<String>()
        val syncedSongIds = mutableListOf<String>()
        var capturedEventListener: CoreEventListener? = null
        var getTracksByIdsCalls: Int = 0
        val moves = mutableListOf<Triple<String, FfiPlaybackSnapshot, String?>>()
        val published = mutableListOf<FfiPlaybackSnapshot>()
        val sentCommands = mutableListOf<Pair<String, FfiConnectCommand>>()
        // Two removals can be sent at the same moment.
        val deletedTrackIds = CopyOnWriteArrayList<String>()
        val enqueuedMutations = CopyOnWriteArrayList<FfiOutboxMutation>()
        var oneStarKnown: Boolean? = false
        /** The connection on which the server tells about changes. */
        var oneStarLine = true
        var oneStarServer: suspend () -> Boolean? = { false }
        var oneStarSave: suspend (Boolean) -> Unit = { oneStarKnown = it }
        val oneStarWrites = mutableListOf<Boolean>()
        var activeLocaleValue: String = "en"
        var localePreferenceValue: String? = null
        var localeDirty: Boolean = false
        val setActiveLocaleCalls = mutableListOf<String>()
        val setLocalePreferenceCalls = mutableListOf<String?>()
        var bootstrapResponse: FfiClientBootstrap? = null
        var fetchBootstrapHandler: (suspend () -> FfiClientBootstrap?)? = null
        var setLocalePreferenceHandler: (suspend (String?) -> Unit)? = null
        var onSetActiveLocale: ((String) -> Unit)? = null

        override suspend fun getTracksByIds(ids: List<String>): List<FfiTrack> {
            getTracksByIdsCalls++
            onGetTracksByIds?.invoke(ids)
            return ids.mapNotNull { tracks[it] }
        }

        override suspend fun getTrack(trackId: String): FfiTrack? = tracks[trackId]
        override fun close() = Unit
        override fun autoRootTabs(): List<FfiAutoBrowseNode> = emptyList()
        override suspend fun autoChildren(parentId: String): List<FfiAutoBrowseNode> = emptyList()
        override suspend fun autoChildrenWithOffline(parentId: String, offlineOnly: Boolean): List<FfiAutoBrowseNode> = emptyList()
        override suspend fun cachePolicy(): FfiCachePolicy = throw UnsupportedOperationException()
        override suspend fun cacheStats(): FfiCacheStats = throw UnsupportedOperationException()
        override suspend fun clearUnpinnedCache(): ULong = 0uL
        override suspend fun stopDownloads(items: List<String>) = Unit
        override suspend fun checkLibrary(items: List<String>) = Unit
        override suspend fun listedSongs(songs: List<FfiOnlineTrackMatch>): List<FfiTransferState?> = songs.map { null }
        override suspend fun missesSongsOf(album: FfiOnlineAlbumMatch, songs: List<FfiOnlineTrackMatch>) = false
        override suspend fun forgetLooks() = Unit
        override suspend fun followRequest(requestId: String, jobId: String, artist: String, title: String) = Unit
        override suspend fun waitingSources(jobId: String): FfiPickFound? {
            askedOfWaiting += "sources $jobId"
            return waitingFound[jobId]
        }
        override suspend fun dismissWaiting(jobId: String) {
            askedOfWaiting += "dismiss $jobId"
        }
        override suspend fun changePassword(currentPassword: String, newPassword: String): String? = null
        override fun clearEventListener() { capturedEventListener = null }
        override suspend fun clearNavidromeCredentials() = Unit
        override fun clearTransferListener() = Unit
        var onMove: () -> Unit = {}
        var claims = 0
        var onClaim: suspend () -> Unit = {}
        override suspend fun connectClaimActive() {
            claims++
            onClaim()
        }
        override suspend fun connectRenameDevice(name: String) = Unit
        var onSendCommand: suspend (FfiConnectCommand) -> Unit = {}
        override suspend fun connectSendCommand(targetDeviceId: String, command: FfiConnectCommand) {
            onSendCommand(command)
            sentCommands.add(targetDeviceId to command)
        }
        var live = FfiConnectState(
            connected = true,
            devices = emptyList(),
            activeDeviceId = null,
            snapshots = emptyMap(),
        )
        override suspend fun connectState(): FfiConnectState = live
        override suspend fun connectTransferPlaybackTo(
            targetDeviceId: String,
            snapshot: FfiPlaybackSnapshot,
            moveId: String?,
        ) {
            onMove()
            moves.add(Triple(targetDeviceId, snapshot, moveId))
        }
        override suspend fun connectTransfersWs() = Unit
        override suspend fun connectUpdateState(snapshot: FfiPlaybackSnapshot) {
            published.add(snapshot)
        }
        override suspend fun connectUpdateStateForMember(snapshot: FfiPlaybackSnapshot, volume: Boolean?) {
            connectUpdateState(snapshot)
        }
        override suspend fun connectWs(heartbeatIntervalSecs: ULong) = Unit
        override suspend fun coverArtLocalPath(coverArtId: String): String? = null
        override fun coverArtLocalPathSync(coverArtId: String): String? = null
        override suspend fun deadLetterOutbox(): List<FfiOutboxRow> = emptyList()

        /** Told once, like the core does it. */
        var refused: List<FfiRefusedDecision> = emptyList()
        override suspend fun takeRefusedDecisions(): List<FfiRefusedDecision> = refused.also { refused = emptyList() }
        override suspend fun drainOutboxLast() = Unit
        override suspend fun deleteAlbumLocal(albumId: String): Boolean = false
        override suspend fun deletePlaylistLocal(playlistId: String): Boolean = false
        override suspend fun deleteTracksLocal(songIds: List<String>): ULong {
            deletedTrackIds.addAll(songIds)
            return songIds.size.toULong()
        }
        override suspend fun clearTransferHistory(items: List<String>): UInt = 0u
        override suspend fun discardDownloads(item: String, scope: String): FfiDiscardReply =
            throw UnsupportedOperationException()
        override suspend fun dismissTransfers(items: List<String>): UInt = 0u
        override suspend fun jobDiagnosis(jobId: String): FfiDiagnosis = throw UnsupportedOperationException()
        override suspend fun previewDiscard(item: String): FfiDiscardReply = throw UnsupportedOperationException()
        override suspend fun disconnectTransfersWs() = Unit
        override suspend fun disconnectWs() = Unit
        val askedAlbums = mutableListOf<String>()
        var albumRefusal: FfiException? = null
        var songRefusal: FfiDownloadRefusal? = null
        override fun refusal(body: String): FfiDownloadRefusal? = songRefusal
        override suspend fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch): String {
            askedAlbums.add(album.id)
            albumRefusal?.let { throw it }
            return "batch-${album.id}"
        }
        override suspend fun downloadTrack(trackId: String, profile: FfiAudioQualityProfile, pinned: Boolean, pinSource: String?): FfiDownloadOutcome = throw UnsupportedOperationException()
        override suspend fun classifyDiscovery(trackId: String): Boolean? = getTrack(trackId)?.isDiscovery
        override suspend fun discoveryMixSettings(): FfiDiscoveryMixSettings? = null
        override suspend fun setDiscoveryMixSettings(
            expected: FfiDiscoveryMixSettings,
            updated: FfiDiscoveryMixSettings,
        ) = updated
        override fun discoveryHistorySync(): FfiDiscoveryHistory? = null
        override suspend fun discoveryHistory(): FfiDiscoveryHistory? = discoveryHistorySync()
        override suspend fun refreshDiscoveryHistory(): FfiDiscoveryHistory? = discoveryHistory()
        override suspend fun setDiscoveryHistory(expected: FfiDiscoveryHistory, enabled: Boolean) =
            expected.copy(enabled = enabled, generation = expected.generation + 1)
        override suspend fun enqueueDiscoveryPlay(play: FfiDiscoveryPlay): Boolean = false
        override suspend fun drainDiscoveryPlays(): Long? = null
        override suspend fun drainOutbox(): FfiDrainReport = FfiDrainReport(0uL, 0uL, 0uL, null)
        override suspend fun enforceCacheBudget(): ULong = 0uL
        override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long {
            enqueuedMutations.add(mutation)
            return enqueuedMutations.size.toLong()
        }
        override suspend fun enqueueMutationWithKey(mutation: FfiOutboxMutation, idempotencyKey: String): Long = 0L
        override suspend fun fetchBootstrap(): FfiClientBootstrap? {
            val boot = fetchBootstrapHandler?.invoke() ?: bootstrapResponse
            if (boot != null && !localeDirty) {
                val normalized = boot.locale?.trim()?.takeIf {
                    it.isNotEmpty() && !it.equals("auto", ignoreCase = true)
                }
                localePreferenceValue = normalized
                if (normalized != null) {
                    activeLocaleValue = normalized
                }
            }
            return boot
        }
        override fun getActiveLocale(): String = activeLocaleValue
        override fun getLocalePreference(): String? = localePreferenceValue
        override fun setActiveLocale(bcp47: String) {
            setActiveLocaleCalls.add(bcp47)
            activeLocaleValue = bcp47
            onSetActiveLocale?.invoke(bcp47)
        }
        override suspend fun setLocalePreference(locale: String?) {
            setLocalePreferenceCalls.add(locale)
            val handler = setLocalePreferenceHandler
            if (handler != null) {
                handler(locale)
            } else {
                val normalized = locale?.trim()?.takeIf {
                    it.isNotEmpty() && !it.equals("auto", ignoreCase = true)
                }
                localePreferenceValue = normalized
                if (normalized != null) {
                    activeLocaleValue = normalized
                }
            }
        }
        override suspend fun fetchImportChoices(item: String): FfiMatchChoices = throw UnsupportedOperationException()
        override suspend fun getLibraryPreferences() = FfiLibraryPreferences(getAcceptShares(), null)
        override suspend fun setLrclibWordTiming(enabled: Boolean) = enabled

        override suspend fun memberAccess() = FfiMemberAccess("", emptyList())
        override suspend fun memberPlayers() = emptyList<FfiMemberPlayer>()
        override suspend fun grantMember(revision: String, deviceId: String, username: String): FfiMemberAccess =
            throw UnsupportedOperationException()
        override suspend fun revokeMember(revision: String, grantId: String): FfiMemberAccess =
            throw UnsupportedOperationException()
        override suspend fun controlMember(grantId: String, session: String, action: FfiMemberAction): Unit =
            throw UnsupportedOperationException()

        override suspend fun getAcceptShares(): Boolean = true
        override suspend fun getAlbum(albumId: String): FfiAlbum? = null
        override suspend fun getArtist(artistId: String): FfiArtist? = null
        override suspend fun getOrFetchCoverArt(coverArtId: String, size: UInt?): String = ""
        override suspend fun getRemoteAlbum(albumId: String, title: String): FfiRemoteAlbumDetail = throw UnsupportedOperationException()
        override suspend fun getRemoteArtist(artistId: String, name: String?, more: CatalogArtistListener): FfiRemoteArtistDetail = throw UnsupportedOperationException()
        override suspend fun getShareHistory(direction: FfiShareDirection, limit: UInt?, offset: UInt?): FfiShareHistoryPage = throw UnsupportedOperationException()
        override fun isOfflineOnly(): Boolean = false
        var stats: FfiLibraryStats? = null
        override suspend fun libraryStats(): FfiLibraryStats = stats ?: throw UnsupportedOperationException()
        override suspend fun listAlbums(artistId: String?): List<FfiAlbum> = emptyList()
        override suspend fun listArtists(): List<FfiArtist> = emptyList()
        var waitingPicks: List<FfiDiscoveryTrack> = emptyList()
        override suspend fun listDiscoveryTriage(pendingOnly: Boolean): List<FfiDiscoveryTrack> = waitingPicks
        override suspend fun listOfflineTracks(): List<FfiDownloadOutcome> = emptyList()
        override suspend fun listPinnedTargets(): List<FfiPinState> = emptyList()
        override suspend fun recordListen(listen: org.soulbeet.core.FfiListen) = Unit
        override suspend fun syncResumePoints() = Unit
        override suspend fun resumeTiles(): List<org.soulbeet.core.FfiResumeTile> = emptyList()
        override suspend fun listPlaylists(): List<FfiPlaylist> = emptyList()
        override suspend fun listShareRecipients(songId: String?, albumId: String?): List<FfiShareRecipient> = emptyList()
        override suspend fun listStarredTracks(): List<FfiTrack> = emptyList()
        override suspend fun libraryInsights(): org.soulbeet.core.FfiLibraryInsights = throw UnsupportedOperationException()
        override suspend fun hasSynced(): Boolean = true
        override suspend fun hasMusicServer(): Boolean = true
        var refusedHearts: List<org.soulbeet.core.RefusedHeart> = emptyList()
        override suspend fun takeRefusedHearts(): List<org.soulbeet.core.RefusedHeart> =
            refusedHearts.also { refusedHearts = emptyList() }
        var refusedDeletions: List<org.soulbeet.core.RefusedDeletion> = emptyList()
        override suspend fun takeRefusedRatings(): List<org.soulbeet.core.RefusedRating> = emptyList()

        override suspend fun takeRefusedDeletions(): List<org.soulbeet.core.RefusedDeletion> =
            refusedDeletions.also { refusedDeletions = emptyList() }
        override suspend fun takeHeartOffWithUndo(songId: String) = Unit
        override suspend fun sendHeart(songId: String) = Unit
        override suspend fun isHeartAhead(songId: String): Boolean = false
        override suspend fun listTracks(query: String?, sort: FfiTrackSort, ascending: Boolean, offlineOnly: Boolean, starredOnly: Boolean, limit: UInt, offset: UInt): FfiTrackPage = throw UnsupportedOperationException()
        override suspend fun listTracksByAlbum(albumId: String): List<FfiTrack> = emptyList()
        override suspend fun listTracksByPlaylist(playlistId: String): List<FfiTrack> = emptyList()
        override suspend fun loadPlaybackSession(): FfiPersistedPlaybackSession? = null
        override fun openSourcePick(
            target: FfiPickTarget,
            found: FfiPickFound?,
            listener: SourcePickListener,
        ): SourcePickHandle = picks.open(target, found, listener)
        override suspend fun directSearchServices(): List<FfiDirectService> = emptyList()

        override suspend fun outboxSummary(): FfiOutboxSummary = throw UnsupportedOperationException()
        override suspend fun pendingOutbox(): List<FfiOutboxRow> = emptyList()
        override suspend fun pin(target: FfiPinTarget): List<String> = emptyList()
        override suspend fun pendingManualPinTracks(target: FfiPinTarget): org.soulbeet.core.FfiPendingPin = org.soulbeet.core.FfiPendingPin(emptyList(), emptyList(), false)
        override suspend fun stopPinDownload(target: FfiPinTarget): Boolean = false
        override suspend fun nextPinRetryAt(): Long? = null
        override suspend fun prefetchQueue(queueTrackIds: List<String>, currentIndex: UInt, profile: FfiAudioQualityProfile, isWifi: Boolean): List<String> = emptyList()
        override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice, job: String?) = Unit
        override fun setLibraryImportsListener(listener: LibraryImportsListener?) = Unit
        override fun showLibraryImports(isShown: Boolean) = Unit
        override fun refreshLibraryImports() = Unit
        override fun showImportKind(importId: String, kind: FfiOpenKind) = Unit
        override fun turnImportSong(importId: String, forward: Boolean) = Unit
        override fun readImportSongsAgain(importId: String) = Unit
        override suspend fun controlLibraryImport(importId: String, control: FfiImportControl, heldMs: ULong): FfiImportRefusal? = null
        override suspend fun importLibrarySong(importId: String, songId: String, choice: FfiImportChoice, heldMs: ULong): FfiImportRefusal? = null
        override suspend fun removeLibrarySong(importId: String, songId: String, heldMs: ULong): FfiImportRefusal? = null
        override suspend fun playbackSessionHeaders(url: String): List<FfiHttpHeader> = throw UnsupportedOperationException()
        override suspend fun resolvePlaybackSource(trackId: String, profile: FfiAudioQualityProfile): FfiPlaybackSource = throw UnsupportedOperationException()
        override suspend fun resolveStreamSource(trackId: String, profile: FfiAudioQualityProfile): FfiPlaybackSource = throw UnsupportedOperationException()
        override suspend fun resolvePlaybackSourceWithOffline(
            trackId: String,
            profile: FfiAudioQualityProfile,
            offlineOnly: Boolean,
        ): FfiPlaybackSource = throw UnsupportedOperationException()
        override suspend fun retryDeadLetters(): ULong = 0uL
        override suspend fun runAutoCacheRules(profile: FfiAudioQualityProfile, isWifi: Boolean): List<String> = emptyList()
        override suspend fun savePlaybackSession(session: FfiPersistedPlaybackSession) = Unit
        override suspend fun search(query: String, limit: UInt): FfiSearchResults = throw UnsupportedOperationException()
        override suspend fun searchLocal(query: String, limit: UInt): FfiSearchResults = throw UnsupportedOperationException()
        override suspend fun searchRemote(query: String, provider: String?, limit: UInt, more: CatalogSearchListener): FfiRemoteCatalogResults = throw UnsupportedOperationException()
        override suspend fun catalogCover(releaseMbid: String, releaseGroupMbid: String?): ByteArray? = null
        override suspend fun findClips(ask: FfiClipAsk): FfiClipAnswer = error("nobody has clips")
        override suspend fun setAcceptShares(acceptShares: Boolean): Boolean = acceptShares
        override fun oneStarDeletion(): Boolean? = oneStarKnown.takeIf { it == true || oneStarLine }
        override fun oneStarDeletionRead(): Boolean? = oneStarKnown
        override suspend fun refreshOneStarDeletion(): Boolean? {
            oneStarKnown = runCatching { oneStarServer() }.onFailure { oneStarKnown = null }.getOrThrow()
            return oneStarDeletion()
        }
        override suspend fun setOneStarDeletion(on: Boolean) {
            oneStarWrites += on
            oneStarKnown = null
            oneStarSave(on)
        }
        override suspend fun setCachePolicy(policy: FfiCachePolicy) = Unit
        override fun setSharedAudioStorage(storage: org.soulbeet.core.SharedAudioStorage) = Unit
        override fun setEventListener(listener: CoreEventListener) {
            capturedEventListener = listener
        }
        override fun setOfflineOnly(offlineOnly: Boolean) = Unit
        override fun setTransferListener(listener: TransferEventListener) {
            capturedTransferListener = listener
        }
        var capturedTransferListener: TransferEventListener? = null
        override suspend fun getMixesValidUntilUnixMs(): Long? = null
        override fun setWeatherCoordinates(lat: Double?, lon: Double?) = Unit
        override suspend fun syncContextualMixesIfStale(force: Boolean): Boolean = false
        override suspend fun shareTracks(request: FfiShareTracksRequest): FfiShareTracksResponse = throw UnsupportedOperationException()
        override suspend fun shutdown() = Unit
        override suspend fun syncNow(forceFull: Boolean): FfiSyncReport = throw UnsupportedOperationException()
        override suspend fun syncSongById(songId: String): FfiTrack? {
            syncedSongIds.add(songId)
            onSongSync?.invoke()
            return remoteTracks[songId] ?: tracks[songId]
        }
        override suspend fun transferSnapshot(): FfiTransferSnapshot = throw UnsupportedOperationException()
        override suspend fun unpin(target: FfiPinTarget): ULong = 0uL
        override suspend fun setNavidromeCredentials(creds: FfiNavidromeCredentials) = Unit
        override suspend fun setSoulbeetAuth(auth: FfiSoulbeetAuth) = Unit
        override suspend fun renewSoulbeetAuth(expected: FfiSoulbeetAuth, renewed: FfiSoulbeetAuth) = true
        override suspend fun voiceSearch(query: String): FfiVoiceMatchResult? = null
        override suspend fun voiceSearchWithOffline(query: String, offlineOnly: Boolean): FfiVoiceMatchResult? = null
        override suspend fun warmCoverArtCache(maxItems: UInt, size: UInt?): UInt = 0u
        override suspend fun checkShareTarget(songId: String?, albumId: String?): FfiShareTargetCheck = throw UnsupportedOperationException()
        override suspend fun endlessNextWithOffline(req: FfiEndlessRequest, offlineOnly: Boolean): FfiEndlessResponse =
            endlessNext(req)
        override suspend fun endlessNext(req: FfiEndlessRequest): FfiEndlessResponse =
            FfiEndlessResponse(tracks = emptyList(), feel = req.feel ?: FfiEndlessFeel.BALANCED, usedSonic = false)
        override suspend fun startRadio(seedSongId: String?, seedArtist: String?, limit: UInt): List<FfiEndlessTrack> = emptyList()
        override suspend fun syncEndlessSettings(
            previous: FfiEndlessSettings,
            edit: FfiEndlessSettings?,
            replay: Boolean,
            useLocal: Boolean?,
        ): FfiEndlessState = FfiEndlessState(edit ?: previous, FfiEndlessSync.CURRENT)
        override suspend fun isSonicAvailable(): Boolean = false
        override suspend fun listNotifications(limit: UInt?, offset: UInt?, unreadOnly: Boolean?): FfiNotificationListPage =
            FfiNotificationListPage(items = emptyList(), unreadCount = 0uL, nextCursor = null, newestId = null)
        override suspend fun getUnreadNotificationCount(): ULong = 0uL
        override suspend fun markNotificationsRead(ids: List<String>, all: Boolean): ULong = 0uL
        override suspend fun markAllNotificationsRead(upTo: String?): ULong = 0uL
        override suspend fun dismissNotifications(ids: List<String>, all: Boolean): ULong = 0uL
        override suspend fun getShareBatch(batchId: String, recipientUserId: String?): FfiShareBatchDetail =
            throw UnsupportedOperationException()
    }
}

internal fun sampleTrack(id: String, title: String, artist: String): FfiTrack = FfiTrack(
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
    rgTrackGain = null,
    rgAlbumGain = null,
    rgTrackPeak = null,
    rgAlbumPeak = null,
    updatedAt = 0L,
)
