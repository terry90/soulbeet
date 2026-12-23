package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxRow
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SongDecisionLock.Companion.NEXT_SONG_LOCK_MS

/** Drop, Keep, the favorite, the stars and Undo while this phone controls a TV. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RemoteDecisionTest {
    private val testDispatcher = StandardTestDispatcher()
    private lateinit var vm: MainViewModel
    private lateinit var core: ConnectRemoteControlTest.StubCoreClient

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
        vm = MainViewModel(ApplicationProvider.getApplicationContext<Application>())
        core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        vm.queueCuts = FakeQueueCuts()
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun snapshot(queue: List<String>, at: Int = 0, pending: Boolean = true, playing: Boolean = true) =
        FfiPlaybackSnapshot(
            songId = queue.getOrNull(at),
            title = queue.getOrNull(at),
            artist = "Artist",
            album = "Album",
            coverArtId = null,
            isPlaying = playing,
            positionMs = 10_000uL,
            durationMs = 180_000uL,
            queueSongIds = queue,
            queueEndless = emptyList(),
            queueIndex = at.toUInt(),
            queueWindowStart = 0u,
            volume = 0.8f,
            isPendingDiscovery = pending,
            updatedAtUnix = 1_000L,
            updatedAtMs = 1_000_000L,
            shuffle = false,
            repeatMode = FfiConnectRepeatMode.OFF,
            muted = false,
            queueTracks = queue.map { FfiConnectQueueItem(it, it, "Artist", "Album", null, 180_000uL) },
            queueTracksOffset = 0u,
            endless = false,
        )

    private fun device(id: String, name: String, shown: FfiPlaybackSnapshot?) =
        FfiConnectDevice(id, name, FfiDevicePlatform.ANDROID, id == "tv", 1_000L, shown)

    private fun online(vararg devices: FfiConnectDevice) = FfiConnectState(
        connected = true,
        devices = devices.toList(),
        activeDeviceId = devices.firstOrNull { it.isActive }?.deviceId,
        snapshots = emptyMap(),
    )

    private fun tvShows(shown: FfiPlaybackSnapshot) =
        vm.onConnectStateUpdated(online(device("tv", "Living room", shown), device("pc", "Studio", null)))

    private fun controlTv(shown: FfiPlaybackSnapshot) {
        tvShows(shown)
        vm.selectRemoteDeviceToControl("tv")
        assertTrue(vm.uiState.value.isRemoteControlling)
    }

    private val song: DecisionSong get() = checkNotNull(vm.uiState.value.playingSong)

    private fun press(decision: SongDecision) = vm.decisions.decide(song, decision)

    private val sent get() = core.sentCommands.toList()

    private fun TestScope.passes(ms: Long) {
        ShadowSystemClock.advanceBy(Duration.ofMillis(ms))
        advanceTimeBy(ms)
        runCurrent()
    }

    /** The clock of a song that plays on the TV never rests, so it ends with the test. */
    private fun controlling(body: suspend TestScope.() -> Unit) = runTest(testDispatcher) {
        try {
            body()
        } finally {
            vm.viewModelScope.cancel()
        }
    }

    /** The commit of a removal starts on a real thread, outside the test scheduler. */
    private fun TestScope.waitFor(what: () -> Boolean) {
        val end = System.nanoTime() + 5_000_000_000
        runCurrent()
        while (!what() && System.nanoTime() < end) {
            Thread.sleep(5)
            runCurrent()
        }
        assertTrue(what())
    }

    @Test
    fun aDroppedSongTakesNoSecondDecisionWhileTheTvStillShowsIt() = controlling {
        controlTv(snapshot(listOf("a", "b")))
        press(SongDecision.DROP)
        runCurrent()
        assertTrue(vm.uiState.value.isDecisionOff(song))
        for (again in listOf(SongDecision.DROP, SongDecision.KEEP, SongDecision.FAVORITE_AND_KEEP)) {
            passes(NEXT_SONG_LOCK_MS)
            press(again)
            runCurrent()
        }
        assertEquals(1, sent.size)

        passes(5_000)
        waitFor { vm.uiState.value.removals.isEmpty() }
        val drop = FfiOutboxMutation.Drop("a", discoveryTrackId = null, confirmDelete = false)
        assertEquals(listOf<FfiOutboxMutation>(drop), core.enqueuedMutations)
        press(SongDecision.DROP)
        press(SongDecision.KEEP)
        passes(6_000)
        assertEquals("the song is gone and the TV has not heard of it yet", 1, sent.size)
        assertEquals(1, core.enqueuedMutations.size)

        tvShows(snapshot(listOf("b")))
        assertFalse(vm.uiState.value.isDecisionOff(song))
        press(SongDecision.DROP)
        runCurrent()
        assertEquals(2, sent.size)
    }

    @Test
    fun aKeptSongStaysKeptWhateverTheTvStillSays() = controlling {
        for (decision in listOf(SongDecision.KEEP, SongDecision.FAVORITE_AND_KEEP)) {
            val id = decision.name
            controlTv(snapshot(listOf(id)))
            press(decision)
            assertFalse("at once", vm.uiState.value.effectivePlayback.isPendingDiscovery)
            for (playing in listOf(true, false)) {
                tvShows(snapshot(listOf(id), playing = playing))
                assertFalse("$decision, playing $playing", vm.uiState.value.effectivePlayback.isPendingDiscovery)
                runCurrent()
                assertTrue(vm.uiState.value.remoteQueueTracks.none { it.isDiscovery })
            }
            passes(NEXT_SONG_LOCK_MS)
            press(decision)
            press(SongDecision.DROP)
            runCurrent()
            assertTrue(core.enqueuedMutations.none { it is FfiOutboxMutation.Unstar || it is FfiOutboxMutation.Drop })
            assertEquals("a library song is only asked about", emptyList<Any>(), vm.uiState.value.removals)
            passes(NEXT_SONG_LOCK_MS)
        }
    }

    @Test
    fun aSongThatAnotherDeviceDecidedAboutIsDecidedHereToo() = controlling {
        controlTv(snapshot(listOf("kept", "loved", "dropped")))
        vm.applyRemoteCurationPatch(FfiCurationPatch("kept", null, null, dropped = false, kept = true))
        assertFalse(vm.uiState.value.effectivePlayback.isPendingDiscovery)
        vm.applyRemoteCurationPatch(FfiCurationPatch("loved", true, null, dropped = false, kept = null))
        tvShows(snapshot(listOf("loved", "dropped")))
        assertFalse(vm.uiState.value.effectivePlayback.isPendingDiscovery)

        tvShows(snapshot(listOf("dropped", "next")))
        vm.applyRemoteCurationPatch(FfiCurationPatch("dropped", null, null, dropped = true, kept = null))
        assertTrue(vm.uiState.value.isDecisionOff(song))
        press(SongDecision.KEEP)
        runCurrent()
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
    }

    @Test
    fun aSongThatCouldNotBeKeptWaitsAgain() = controlling {
        controlTv(snapshot(listOf("a")))
        press(SongDecision.KEEP)
        runCurrent()
        core.refusedMutations = listOf(FfiOutboxRow(1L, "key", "keep", "a", "{}", 0L, 1L, "gone", 0L, true))
        vm.giveBackRefusedKeeps()
        assertTrue(vm.uiState.value.effectivePlayback.isPendingDiscovery)
    }

    @Test
    fun theHeartChangesWhatTheListenerSeesAndNotTheSongThatIsPausedHere() = controlling {
        val here = mutableListOf<String>()
        vm.toggleStarHere = { here.add(it) }
        controlTv(snapshot(listOf("a"), pending = false))
        for (shown in listOf(true, false)) {
            vm.updateUiStateForTest {
                it.copy(
                    playback = MediaPlaybackUiState(currentTrackId = "a", isStarred = !shown),
                    remoteTrackDetails = sampleTrack("a", "a", "Artist").copy(starred = shown),
                )
            }
            press(SongDecision.FAVORITE)
            runCurrent()
        }
        assertEquals(emptyList<String>(), here)
        assertEquals(
            listOf(FfiOutboxMutation.Unstar("a", null), FfiOutboxMutation.Star("a", null)),
            core.enqueuedMutations,
        )

        vm.switchToLocalControl()
        runCurrent()
        vm.updateUiStateForTest { it.copy(playback = MediaPlaybackUiState(currentTrackId = "a")) }
        press(SongDecision.FAVORITE)
        runCurrent()
        assertEquals("the player here answers for its own song", listOf("a"), here)
    }

    @Test
    fun aRemovalNamesTheSongOfItsRowAndTheLastCopyGoesFirst() = controlling {
        controlTv(snapshot(listOf("a", "b", "a", "c", "a"), at = 1))
        vm.removeQueueItemAt(3)
        vm.decisions.decide(DecisionSong("a", "a", isDiscovery = true), SongDecision.DROP)
        runCurrent()
        assertEquals(
            listOf(3u to "c", 4u to "a", 2u to "a", 0u to "a").map { (row, id) ->
                "tv" to FfiConnectCommand.RemoveFromQueue(row, id)
            },
            sent,
        )
    }

    @Test
    fun commandsLeaveInTheOrderOfThePressesAlsoWhenTheFirstOneIsSlow() = controlling {
        controlTv(snapshot(listOf("a", "b", "a")))
        core.onSendCommand = { command -> if ((command as? FfiConnectCommand.RemoveFromQueue)?.index == 2u) delay(3_000) }
        press(SongDecision.DROP)
        vm.skipNext()
        vm.enqueueTracksNext(listOf(sampleTrack("later", "Later", "Artist")))
        runCurrent()
        assertEquals(emptyList<Any>(), sent)
        passes(3_000)
        assertEquals(
            listOf(
                FfiConnectCommand.RemoveFromQueue(2u, "a"),
                FfiConnectCommand.RemoveFromQueue(0u, "a"),
                FfiConnectCommand.Next,
                FfiConnectCommand.EnqueueNext(listOf("later")),
            ),
            sent.map { it.second },
        )
    }

    private fun undo() = vm.undo(checkNotNull(vm.uiState.value.undoNotice).key)

    private val notice get() = vm.uiState.value.notice

    @Test
    fun undoBringsTheSongBackOnTheDeviceItWasDroppedFrom() = controlling {
        for (other in listOf<() -> Unit>({}, { vm.selectRemoteDeviceToControl("pc") }, { vm.switchToLocalControl() })) {
            core.sentCommands.clear()
            controlTv(snapshot(listOf("a", "b", "a")))
            press(SongDecision.DROP)
            runCurrent()
            tvShows(snapshot(listOf("b")))
            other()
            undo()
            runCurrent()
            assertEquals(
                listOf(
                    "tv" to FfiConnectCommand.RemoveFromQueue(2u, "a"),
                    "tv" to FfiConnectCommand.RemoveFromQueue(0u, "a"),
                    "tv" to FfiConnectCommand.EnqueueNext(listOf("a")),
                ),
                sent,
            )
            assertEquals("Restored “a”", notice?.message)
            passes(20_000)
            assertEquals("the server hears nothing", emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
        }
    }

    @Test
    fun restoredIsOnlySaidWhenTheSongIsBack() = controlling {
        val gone = { vm.onConnectStateUpdated(online(device("pc", "Studio", null))) }
        val refused = { core.onSendCommand = { error("closed") } }
        for (trouble in listOf(gone, refused)) {
            controlTv(snapshot(listOf("a")))
            press(SongDecision.DROP)
            runCurrent()
            trouble()
            undo()
            runCurrent()
            assertEquals("Couldn’t bring “a” back on Living room", notice?.message)
            assertTrue(notice?.isError == true)
            assertEquals("it stays in Discovery", emptyList<Any>(), vm.uiState.value.removals)
            passes(20_000)
        }
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
    }

    @Test
    fun undoOfASongThatOnlyStoodInAListAsksNoOtherDevice() = controlling {
        controlTv(snapshot(listOf("a")))
        vm.decisions.decide(DecisionSong("elsewhere", "Elsewhere", isDiscovery = true), SongDecision.DROP)
        runCurrent()
        undo()
        runCurrent()
        assertEquals(emptyList<Any>(), sent)
        assertEquals("Restored “Elsewhere”", notice?.message)
    }
}
