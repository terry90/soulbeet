package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.tv.TvConnectEvent
import org.soulbeet.app.tv.tvHandoff
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiMoveReceipt
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaRepository

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class, qualifiers = "television")
@OptIn(ExperimentalCoroutinesApi::class)
class TvConnectTest {
    private val config = PersistedAppConfig(
        serverUrl = "https://music.test", authKind = StoredAuthKind.BEARER, authToken = "test", deviceId = "tv",
    )
    private val snapshot = buildPlaybackSnapshotFromState(
        MediaPlaybackUiState(
            currentTrackId = "song", queueTrackIds = listOf("song"), isPlaying = true,
            title = "Song", artist = "Artist", coverArtId = "cover",
        ),
        0L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF,
    )
    private val pc = FfiConnectDevice("web", "Studio PC", FfiDevicePlatform.WEB, true, 1L, snapshot)
    private val online = FfiConnectState(true, listOf(pc), pc.deviceId, mapOf(pc.deviceId to snapshot))
    private val screen = AppUiState(config = config, connectState = online)
    private val load = FfiConnectCommand.LoadQueue(listOf("song"), 0u, 0uL, true)
    private var hydration: CompletableDeferred<Unit>? = null
    private var hydrationCancelled = false
    private var finishLookupOnCancel = false
    private val stub = ConnectRemoteControlTest.StubCoreClient(
        tracks = mapOf("song" to sampleTrack("song", "Song", "Artist")),
        onGetTracksByIds = {
            hydration?.let { gate ->
                try {
                    if (finishLookupOnCancel) withContext(NonCancellable) { gate.await() } else gate.await()
                } finally {
                    hydrationCancelled = !gate.isCompleted
                }
            }
        },
    )
    private val bridge = ConnectRemoteControlTest.FakeConnectPlaybackBridge()
    private val repository = SoulbeetMediaRepository()
    private var live = online
    private var claims = 0
    private var dials = 0
    private var disconnects = 0
    private val published = mutableListOf<FfiPlaybackSnapshot>()
    private val core = object : CoreClient by stub {
        override suspend fun connectUpdateState(snapshot: FfiPlaybackSnapshot) { published += snapshot }
        override suspend fun connectState() = live
        override suspend fun connectClaimActive() { claims++ }
        override suspend fun connectWs(heartbeatIntervalSecs: ULong) { dials++ }
        override suspend fun disconnectWs() { disconnects++ }
    }

    private fun withTv(block: suspend TestScope.(SoulbeetConnectController) -> Unit) = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        SoulbeetApplication.setForegroundForTesting(true)
        val controller = SoulbeetConnectController(
            appContext = ApplicationProvider.getApplicationContext<Application>(),
            appScope = backgroundScope,
            playbackBridge = bridge,
            mediaRepository = repository,
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
            configProvider = { config },
        )
        try {
            controller.attachCore(core)
            runCurrent()
            block(controller)
        } finally {
            controller.detachAndDisconnect(core)
            SoulbeetApplication.setForegroundForTesting(false)
        }
    }

    @Test
    fun onlyOffersLiveRemoteMusicWhileTvIsIdle() {
        val offer = requireNotNull(screen.tvHandoff)
        assertEquals(pc.name, offer.deviceName)
        assertEquals("Song", offer.title)
        assertEquals("Artist", offer.artist)
        assertEquals("cover", offer.coverArtId)
        assertEquals(offer, screen.copy(playback = MediaPlaybackUiState(currentTrackId = "paused")).tvHandoff)
        assertNull(screen.copy(config = config.copy(offlineOnly = true)).tvHandoff)
        assertNull(screen.copy(config = config.copy(deviceId = pc.deviceId)).tvHandoff)
        assertNull(screen.copy(playback = MediaPlaybackUiState(isPlaying = true)).tvHandoff)
        val ended = MediaPlaybackUiState(currentTrackId = "done", playWhenReady = true, endlessEnabled = false)
        assertEquals(offer, screen.copy(playback = ended).tvHandoff)
        assertNull(screen.copy(playback = ended.copy(isBuffering = true)).tvHandoff)
        assertNull(screen.copy(playback = ended.copy(isSeekPending = true)).tvHandoff)
        assertNull(screen.copy(playback = ended.copy(endlessEnabled = true, endlessLoading = true)).tvHandoff)
        assertNull(screen.copy(connectState = online.copy(connected = false)).tvHandoff)
        assertNull(screen.copy(connectState = online.copy(devices = emptyList())).tvHandoff)
        val paused = online.copy(snapshots = mapOf(pc.deviceId to snapshot.copy(isPlaying = false)))
        assertNull(screen.copy(connectState = paused).tvHandoff)
    }

    @Test
    fun aTvConfirmsMusicThatWasSentToItLikeEveryOtherDevice() = withTv { controller ->
        val listener = requireNotNull(stub.capturedEventListener)
        listener.onConnectStateChanged(online)
        val move = FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", snapshot, "m1"))
        listener.onConnectEvent(move)
        listener.onConnectEvent(move)
        runCurrent()
        assertEquals(1, bridge.playQueueCalls.size)
        controller.pushPlaybackSnapshotNow()
        assertEquals(FfiMoveReceipt("m1", false), published.last().receipt)
        repository.updateActiveTrack("song", "Song", "", "", null, 100_000, listOf("song"), 0, false, false, 0, false, null)
        repository.updatePlaybackStatus(true, false, 0, 100_000, playWhenReady = true)
        controller.pushPlaybackSnapshotNow()
        assertEquals(FfiMoveReceipt("m1", true), published.last().receipt)
    }

    @Test
    fun explicitClaimChecksTheSourceOnceAndReportsTheDeviceAfterLoadingItsQueue() = withTv { controller ->
        val tv = requireNotNull(controller.tvConnect)
        val events = mutableListOf<TvConnectEvent>()
        backgroundScope.launch { tv.events.collect { events.add(it) } }
        val listener = requireNotNull(stub.capturedEventListener)
        listener.onConnectStateChanged(online)
        runCurrent()
        assertTrue(bridge.playQueueCalls.isEmpty())
        assertEquals(0, claims)

        val offer = requireNotNull(screen.tvHandoff)
        live = online.copy(snapshots = mapOf(pc.deviceId to snapshot.copy(songId = "changed")))
        tv.claim(offer, core) { screen }
        runCurrent()
        assertEquals(0, claims)
        assertTrue(events.single().failed)
        events.clear()

        live = online
        val claim = launch { tv.claim(offer, core) { screen } }
        launch { tv.claim(offer, core) { screen } }
        runCurrent()
        assertEquals(1, claims)
        assertTrue(claim.isActive)
        assertTrue(events.isEmpty())
        listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", snapshot, moveId = null)))
        runCurrent()
        assertTrue(claim.isCompleted)
        assertEquals("song", bridge.playQueueCalls.single().tracks.single().id)
        assertTrue(events.single().transfer)
        assertTrue(events.single().started)
        assertTrue(events.single().message.contains(pc.name))
        repository.updatePlaybackStatus(true, false, 0, 100_000)
        listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.Pause))
        runCurrent()
        assertEquals(1, bridge.pauseCount)
        assertEquals(2, events.size)
        assertFalse(events.last().transfer)
        assertTrue(events.last().message.contains(pc.name))
    }

    @Test
    fun idlePauseIsSilentAndOnlyTheFirstAutoplayOpensThePlayer() = withTv { controller ->
        val tv = requireNotNull(controller.tvConnect)
        val events = mutableListOf<TvConnectEvent>()
        backgroundScope.launch { tv.events.collect { events.add(it) } }
        val listener = requireNotNull(stub.capturedEventListener)
        listener.onConnectStateChanged(online)
        listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.Pause))
        runCurrent()
        assertTrue(events.isEmpty())
        assertEquals(1, bridge.pauseCount)

        val gate = CompletableDeferred<Unit>()
        hydration = gate
        listener.onConnectEvent(FfiConnectEvent.Command("web", load))
        runCurrent()
        assertTrue(events.isEmpty())
        gate.complete(Unit)
        runCurrent()
        assertTrue(bridge.playQueueCalls.single().autoPlay)
        assertTrue(events.single().started)
        assertFalse(events.single().transfer)
        assertTrue(events.single().message.contains(pc.name))

        repository.updatePlaybackStatus(true, false, 0, 100_000)
        listener.onConnectEvent(FfiConnectEvent.Command("web", load))
        runCurrent()
        assertEquals(2, events.size)
        assertFalse(events.last().started)
        repository.updatePlaybackStatus(false, false, 0, 100_000)
        listener.onConnectEvent(FfiConnectEvent.Command("web", load.copy(autoplay = false)))
        runCurrent()
        assertEquals(3, events.size)
        assertFalse(events.last().started)
    }

    private fun leaveWhileLoading(command: FfiConnectCommand) = withTv { controller ->
        val gate = CompletableDeferred<Unit>()
        hydration = gate
        controller.launchConnectWsDial(core, config)
        runCurrent()
        val claim = if (command is FfiConnectCommand.TransferPlayback) {
            launch { requireNotNull(controller.tvConnect).claim(requireNotNull(screen.tvHandoff), core) { screen } }
        } else null
        runCurrent()
        val listener = requireNotNull(stub.capturedEventListener)
        listener.onConnectEvent(FfiConnectEvent.Command("web", command))
        runCurrent()
        assertEquals(1, stub.getTracksByIdsCalls)
        assertTrue(bridge.playQueueCalls.isEmpty())
        SoulbeetApplication.setForegroundForTesting(false)
        runCurrent()
        assertTrue(hydrationCancelled)
        if (claim != null) assertTrue(claim.isCancelled)
        gate.complete(Unit)
        runCurrent()
        assertTrue(bridge.playQueueCalls.isEmpty())
        assertEquals(1, disconnects)
        assertEquals(1, dials)
        assertNull(controller.connectState.value)
    }

    @Test
    fun idleExitCancelsIncomingQueue() = leaveWhileLoading(load)

    @Test
    fun idleExitCancelsIncomingTransfer() =
        leaveWhileLoading(FfiConnectCommand.TransferPlayback("web", snapshot, moveId = null))

    @Test
    fun readyToPlayOnlyKeepsAnActiveBufferSeekOrRefillConnectedInBackground() = withTv { controller ->
        controller.launchConnectWsDial(core, config)
        repository.updatePlaybackStatus(false, true, 0, 100_000, playWhenReady = true)
        runCurrent()
        SoulbeetApplication.setForegroundForTesting(false)
        runCurrent()
        assertEquals(0, disconnects)
        repository.updatePlaybackStatus(false, false, 0, 100_000, isSeekPending = true)
        runCurrent()
        assertEquals(0, disconnects)
        repository.updateEndlessLoading(true)
        repository.updatePlaybackStatus(false, false, 100_000, 100_000, isSeekPending = false)
        runCurrent()
        assertEquals(0, disconnects)
        repository.updateEndlessLoading(false)
        runCurrent()
        assertEquals(1, disconnects)
        assertNull(controller.connectState.value)
    }

    @Test
    fun aTimedOutClaimCannotStartMusicAfterTheLookupFinishes() = withTv { controller ->
        val tv = requireNotNull(controller.tvConnect)
        val listener = requireNotNull(stub.capturedEventListener)
        val events = mutableListOf<TvConnectEvent>()
        backgroundScope.launch { tv.events.collect { events.add(it) } }
        val gate = CompletableDeferred<Unit>()
        hydration = gate
        val offer = requireNotNull(screen.tvHandoff)
        val transfer = FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", snapshot, moveId = null))
        launch { tv.claim(offer, core) { screen } }
        runCurrent()
        listener.onConnectEvent(transfer)
        runCurrent()
        assertEquals(1, stub.getTracksByIdsCalls)
        advanceTimeBy(15_001)
        runCurrent()
        assertTrue(events.single().failed)

        gate.complete(Unit)
        runCurrent()
        assertEquals(0, bridge.playQueueCalls.size)
        assertTrue(hydrationCancelled)
        assertTrue(events.single().failed)

        launch { tv.claim(offer, core) { screen } }
        runCurrent()
        listener.onConnectEvent(transfer)
        runCurrent()
        assertTrue(bridge.playQueueCalls.single().autoPlay)
        assertEquals(2, events.size)
        assertTrue(events.last().transfer)
    }

    @Test
    fun aClaimThatExpiresBehindAnotherLookupNeverStartsLoading() = withTv { controller ->
        val tv = requireNotNull(controller.tvConnect)
        val listener = requireNotNull(stub.capturedEventListener)
        val gate = CompletableDeferred<Unit>()
        hydration = gate
        finishLookupOnCancel = true
        listener.onConnectEvent(FfiConnectEvent.Command("web", load))
        runCurrent()

        val claim = launch { tv.claim(requireNotNull(screen.tvHandoff), core) { screen } }
        runCurrent()
        listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.TransferPlayback("web", snapshot, moveId = null)))
        advanceTimeBy(15_001)
        runCurrent()
        gate.complete(Unit)
        assertTrue(claim.isCompleted)
        runCurrent()
        assertEquals(0, bridge.playQueueCalls.size)
        assertEquals(1, stub.getTracksByIdsCalls)
    }

    @Test
    fun timingOutAClaimLeavesASeparateMoveFromTheSameDeviceAlone() = withTv { controller ->
        val tv = requireNotNull(controller.tvConnect)
        val gate = CompletableDeferred<Unit>()
        hydration = gate
        val claim = launch { tv.claim(requireNotNull(screen.tvHandoff), core) { screen } }
        runCurrent()
        val move = FfiConnectCommand.TransferPlayback("web", snapshot, moveId = "m1")
        requireNotNull(stub.capturedEventListener).onConnectEvent(FfiConnectEvent.Command("web", move))
        runCurrent()
        advanceTimeBy(15_001)
        runCurrent()
        assertTrue(claim.isCompleted)
        assertFalse(hydrationCancelled)
        gate.complete(Unit)
        runCurrent()
        assertTrue(bridge.playQueueCalls.single().autoPlay)
    }

    @Test
    fun aLostTransferTimesOutAndReleasesTheClaim() = withTv { controller ->
        val tv = requireNotNull(controller.tvConnect)
        val offer = requireNotNull(screen.tvHandoff)
        val events = mutableListOf<TvConnectEvent>()
        backgroundScope.launch { tv.events.collect { events.add(it) } }
        tv.claim(offer, core) { screen }
        runCurrent()
        assertTrue(events.single().failed)
        val retry = launch { tv.claim(offer, core) { screen } }
        runCurrent()
        assertEquals(2, claims)
        retry.cancel()
    }

    @Test
    fun backgroundPlaybackStaysConnectedUntilTheTvBecomesIdle() = withTv { controller ->
        controller.launchConnectWsDial(core, config)
        runCurrent()
        assertEquals(1, dials)
        repository.updatePlaybackStatus(true, false, 0, 100_000)
        runCurrent()
        SoulbeetApplication.setForegroundForTesting(false)
        runCurrent()
        assertEquals(0, disconnects)

        repository.updatePlaybackStatus(false, false, 0, 100_000)
        runCurrent()
        assertEquals(1, disconnects)
        assertNull(controller.connectState.value)
        controller.launchConnectWsDial(core, config, force = true)
        stub.capturedEventListener?.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.Play))
        runCurrent()
        assertEquals(1, dials)
        assertEquals(0, bridge.playCount)
        SoulbeetApplication.setForegroundForTesting(true)
        controller.launchConnectWsDial(core, config)
        runCurrent()
        assertEquals(2, dials)
    }

    /** Who controlled it before a break waits for its state. */
    @Test
    fun anEmptyPlayerTellsItsStateAtEveryConnect() = withTv {
        val listener = requireNotNull(stub.capturedEventListener)
        for (at in 1..2) {
            published.clear()
            listener.onConnectStateChanged(online.copy(connected = false))
            listener.onConnectStateChanged(online)
            runCurrent()
            val told = published.map { it.songId to it.isPlaying }
            assertEquals("connect $at", listOf(null to false), told)
        }
    }

    @Test
    fun aRemovalReachesThePlayerWithTheSongItMeansAndAnOlderDeviceNamesNone() = withTv {
        val listener = requireNotNull(stub.capturedEventListener)
        for (song in listOf("song", null)) {
            listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.RemoveFromQueue(3u, song)))
        }
        runCurrent()
        assertEquals(listOf(3 to "song", 3 to null), bridge.removals)
    }

    /** Also when nothing changes, such as Next on the last song: who pressed waits for the answer. */
    @Test
    fun everyPressOfTheControlsIsAnsweredWithTheState() = withTv {
        val listener = requireNotNull(stub.capturedEventListener)
        listener.onConnectStateChanged(online)
        for (command in listOf(FfiConnectCommand.Play, FfiConnectCommand.Next, FfiConnectCommand.Previous)) {
            advanceTimeBy(1_000)
            runCurrent()
            published.clear()
            listener.onConnectEvent(FfiConnectEvent.Command("web", command))
            advanceTimeBy(1_000)
            runCurrent()
            assertEquals("$command", 1, published.size)
        }
    }

    @Test
    fun aSongThatComesBackReturnsToItsPlaceAndPlaysNextWhenThatIsGone() = withTv {
        val listener = requireNotNull(stub.capturedEventListener)
        bridge.places = setOf("song")
        listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.EnqueueNext(listOf("song"), takenOut = 2u)))
        runCurrent()
        assertEquals(listOf("song" to 2), bridge.returned)
        assertEquals(emptyList<List<String>>(), bridge.enqueueCalls)

        for ((places, copies) in listOf(emptySet<String>() to 2u, setOf("song") to null)) {
            bridge.places = places
            listener.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.EnqueueNext(listOf("song"), copies)))
            runCurrent()
        }
        assertEquals(1, bridge.returned.size)
        assertEquals(listOf(listOf("song"), listOf("song")), bridge.enqueueCalls)
    }

    private fun plays(songId: String, queue: List<String>, playing: Boolean) {
        repository.updateActiveTrack(
            trackId = songId, title = songId, artist = "Artist", album = "Album", coverArtId = null,
            durationMs = 100_000, queueTrackIds = queue, currentIndex = queue.indexOf(songId),
            isPendingDiscovery = true, isStarred = false, userRating = 0, isOfflineCached = false, sourceLabel = null,
        )
        repository.updatePlaybackStatus(playing, false, 0, 100_000, playWhenReady = playing)
    }

    /** What the player told the others after [patch] arrived. No screen of the app is open. */
    private fun TestScope.toldAfter(patch: FfiCurationPatch): FfiPlaybackSnapshot {
        advanceTimeBy(1_000)
        runCurrent()
        published.clear()
        requireNotNull(stub.capturedTransferListener).onDomainChanged("discovery", 2uL, patch, null)
        advanceTimeBy(1_000)
        runCurrent()
        return published.first()
    }

    @Test
    fun aTvWithoutAScreenFollowsADecisionThatWasMadeOnThePhone() = withTv {
        requireNotNull(stub.capturedEventListener).onConnectStateChanged(online)
        for (playing in listOf(true, false)) {
            plays("kept", listOf("kept", "next"), playing)
            assertFalse(toldAfter(FfiCurationPatch("kept", null, null, null, kept = true)).isPendingDiscovery)

            plays("loved", listOf("loved", "next"), playing)
            val loved = toldAfter(FfiCurationPatch("loved", true, 4u, null, kept = true))
            assertFalse(loved.isPendingDiscovery)
            assertTrue(repository.playbackState.value.isStarred)
            assertEquals(4, repository.playbackState.value.userRating)
        }
        assertEquals(emptyList<String>(), bridge.upcomingRemovals)
    }

    @Test
    fun aTvWithoutAScreenPlaysADroppedSongToItsEndButNotAgain() = withTv {
        requireNotNull(stub.capturedEventListener).onConnectStateChanged(online)
        plays("dropped", listOf("dropped", "next", "dropped"), playing = true)
        toldAfter(FfiCurationPatch("dropped", null, null, dropped = true, kept = null))
        assertEquals(listOf("dropped"), bridge.upcomingRemovals)
        assertEquals("the song that plays is not stopped", 0, bridge.pauseCount)
        assertEquals("dropped", repository.playbackState.value.currentTrackId)

        requireNotNull(stub.capturedTransferListener)
            .onDomainChanged("discovery", 3uL, FfiCurationPatch("elsewhere", null, null, dropped = true, kept = null), null)
        runCurrent()
        assertEquals("a song that is not here wakes no player", listOf("dropped"), bridge.upcomingRemovals)
    }

    @Test
    fun withAScreenTheScreenDoesIt() = withTv { controller ->
        backgroundScope.launch { controller.events.collect {} }
        runCurrent()
        plays("dropped", listOf("dropped", "dropped"), playing = false)
        requireNotNull(stub.capturedTransferListener)
            .onDomainChanged("discovery", 2uL, FfiCurationPatch("dropped", null, null, dropped = true, kept = null), null)
        runCurrent()
        assertEquals(emptyList<String>(), bridge.upcomingRemovals)
    }
}
