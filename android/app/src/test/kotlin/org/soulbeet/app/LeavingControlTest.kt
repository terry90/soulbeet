package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.InternalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.SongDecisionLock.Companion.NEXT_SONG_LOCK_MS
import org.soulbeet.media.SoulbeetMediaRepository

private const val NOT_REACHED = "Couldn’t reach Living room. Nothing was changed."
private const val BACK_HERE = "You’re back on this device."

/** Who is gone, and what the listener presses then. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class LeavingControlTest {
    private val dispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    private val app = ApplicationProvider.getApplicationContext<Application>() as SoulbeetApplication
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private val handedOver = CopyOnWriteArrayList<ConnectControllerEvent.PlaybackHandedOffLocally>()
    private lateinit var vm: MainViewModel

    @Before
    fun setUp() {
        SoulbeetCoreProvider.install(core)
        vm = models.own(MainViewModel(app))
        vm.coreClientProvider = { core }
        vm.ioDispatcher = dispatcher
        vm.queueCuts = FakeQueueCuts()
    }

    @After
    fun tearDown() {
        ControlledPlayer.show(null)
        SoulbeetCoreProvider.clear()
        SoulbeetMediaRepository.shared.reset()
    }

    private fun TestScope.passes(ms: Long) {
        ShadowSystemClock.advanceBy(Duration.ofMillis(ms))
        advanceTimeBy(ms)
        runCurrent()
    }

    /** Music that plays on tells its state for ever. Waiting for quiet then fails and does not hang. */
    @OptIn(InternalCoroutinesApi::class)
    private fun limited(body: suspend TestScope.() -> Unit) = runTest(dispatcher) {
        val limit = dispatcher.invokeOnTimeout(3_600_000L, { error("It never comes to rest") }, coroutineContext)
        try {
            body()
        } finally {
            limit.dispose()
        }
    }

    private fun test(body: suspend TestScope.() -> Unit) = limited {
        val heard = launch(UnconfinedTestDispatcher(testScheduler)) {
            app.connectController.events.collect {
                if (it is ConnectControllerEvent.PlaybackHandedOffLocally) handedOver.add(it)
            }
        }
        try {
            passes(1)
            vm.phoneQueueChecked = true
            body()
        } finally {
            heard.cancel()
            vm.viewModelScope.cancel()
        }
    }

    /** The phone's own player gets music on real threads, outside the test scheduler. */
    private fun TestScope.waitFor(what: () -> Boolean) {
        val end = System.nanoTime() + 5_000_000_000
        runCurrent()
        while (!what() && System.nanoTime() < end) {
            Thread.sleep(5)
            runCurrent()
        }
        assertTrue(what())
    }

    private fun device(id: String, name: String, shown: FfiPlaybackSnapshot?, active: Boolean) =
        FfiConnectDevice(id, name, FfiDevicePlatform.ANDROID, active, 1_000L, shown)

    private fun online(vararg devices: FfiConnectDevice) =
        FfiConnectState(true, devices.toList(), devices.firstOrNull { it.isActive }?.deviceId, emptyMap())

    private val evening = remoteSnapshot(listOf("a", "b", "c"), at = 1, pending = false)
    private val studio = device("pc", "Studio", remoteSnapshot(listOf("x"), pending = false), active = true)

    private fun tv(shown: FfiPlaybackSnapshot? = evening) = online(device("tv", "Living room", shown, active = true))

    /** This phone has no connection. */
    private val nobody = FfiConnectState(false, emptyList(), null, emptyMap())

    /** The phone and a third device are here, and the third one plays. */
    private val tvGone = online(studio)

    private fun TestScope.controlTv(shown: FfiPlaybackSnapshot? = evening) {
        vm.onConnectStateUpdated(tv(shown))
        vm.selectRemoteDeviceToControl("tv")
        passes(NEXT_SONG_LOCK_MS)
        vm.dismissNotice()
        assertTrue(vm.uiState.value.isRemoteControlling)
    }

    private val notice get() = vm.uiState.value.notice?.message

    /** The row of this phone in Devices. */
    private fun playHere() = vm.transferPlaybackToDevice(vm.uiState.value.config.deviceId)

    private val song = sampleTrack("m", "Mine", "Artist")
    private val pick = TriageCardItem(
        FfiDiscoveryTrack(
            "pick", "m", "Artist", "Mine", "Album", null, "fresh_picks", "weekly_radar", "pending",
            "2026-12-01T12:00:00Z", null, null, false, 1L,
        ),
        song,
        isOfflineCached = false,
    )
    private val shared = FfiShareBatchTrack(
        "share", "Mine", "Artist", "Album", 180u, "m", "al-1", "m", FfiShareBatchTrackStatus.READY,
    )

    private val startsMusic = linkedMapOf<String, () -> Unit>(
        "a song" to { vm.playTrack(song) },
        "the TV's last song in Search" to { vm.pressSearchTrack(song.copy(id = "b")) },
        "the TV's last song in Shared" to { vm.playSharedBatchTrack(shared.copy(songId = "b")) },
        "an album" to { vm.playQueue(listOf(song)) },
        "a playlist" to { vm.playContainer("playlist:evening", "Evening") },
        "the favorites" to { vm.playAllStarredTracks("Favorites") },
        "a new pick" to { vm.playTriageFrom(pick) },
        "a shared song" to { vm.playSharedBatchTrack(shared) },
        "the radio of a song" to { vm.startTrackRadioForTrack(song) },
        "the radio of the song there" to { vm.startTrackRadio() },
        "a song in the queue there" to { vm.playQueueIndex(2) },
    )
    private val steersTheDevice = linkedMapOf<String, () -> Unit>(
        "Play or Pause" to { vm.togglePlayPause() },
        "Next" to { vm.skipNext() },
        "Previous" to { vm.skipPrevious() },
        "the place in the song" to { vm.seekTo(1_000) },
        "shuffle" to { vm.toggleShuffle() },
    )

    @Test
    fun aPressThatStartsMusicPlaysHereOnlyWhenThisPhoneReachesNobody() = test {
        for ((gone, reach) in listOf(tvGone to Reach.DEVICE_GONE, nobody to Reach.NOBODY)) {
            for ((what, press) in startsMusic + steersTheDevice) {
                controlTv()
                vm.updateUiStateForTest {
                    it.copy(starredTracks = listOf(song), triageDeck = listOf(pick), remoteTrackDetails = song)
                }
                vm.onConnectStateUpdated(gone)
                assertEquals(what, reach, vm.uiState.value.reach)
                press()
                runCurrent()
                val playsHere = reach == Reach.NOBODY && what in startsMusic
                assertEquals("$what, $reach", !playsHere, vm.uiState.value.isRemoteControlling)
                assertEquals("$what, $reach: $notice", !playsHere, notice == NOT_REACHED)
                passes(1_000)
                vm.switchToLocalControl()
            }
        }
        assertEquals(emptyList<Any>(), core.sentCommands)
    }

    @Test
    fun theQueueOfTheTvGoesOnHereFromTheChosenRow() = test {
        controlTv()
        waitFor { vm.uiState.value.remoteQueueTracks.size == 3 }
        vm.onConnectStateUpdated(nobody)
        vm.playQueueIndex(2)
        runCurrent()
        assertFalse(vm.uiState.value.isRemoteControlling)
        assertEquals("it does not say that the TV is away", null, notice.takeIf { it == NOT_REACHED })
    }

    @Test
    fun aDeviceThatWasLeftDoesNotTakeThePhoneBack() = test {
        val ways = linkedMapOf<String, TestScope.() -> Unit>(
            "Use local while the TV plays" to { vm.switchToLocalControl() },
            "Use local while the phone has no connection" to {
                vm.onConnectStateUpdated(nobody)
                vm.switchToLocalControl()
            },
            "Use local while the TV is gone and another device plays" to {
                vm.onConnectStateUpdated(tvGone)
                vm.switchToLocalControl()
            },
            "a minute without the TV" to {
                vm.onConnectStateUpdated(tvGone)
                passes(DEVICE_RETURNS_WITHIN_MS)
                assertEquals("Living room disconnected. You’re back on this device.", notice)
            },
        )
        // An empty phone may follow a third device that starts to play.
        val quiet = online(studio.copy(snapshot = studio.snapshot?.copy(isPlaying = false)))
        for ((way, leave) in ways) {
            controlTv()
            leave()
            assertFalse(way, vm.uiState.value.isRemoteControlling)
            for (state in listOf(tv(), nobody, tv(), null, quiet, tv())) {
                vm.onConnectStateUpdated(state)
                assertFalse("$way, then $state", vm.uiState.value.isRemoteControlling)
            }
            // It has stopped in between, so an empty phone may follow what is started there later.
            vm.onConnectStateUpdated(online(device("tv", "Living room", evening.copy(isPlaying = false), active = false)))
            vm.onConnectStateUpdated(tv())
            assertTrue(way, vm.uiState.value.isRemoteControlling)
        }
    }

    @Test
    fun playHereDuringABreakBringsTheMusicOfTheTvAndNotOfAThirdDevice() = test {
        for (gone in listOf(tvGone, nobody)) {
            handedOver.clear()
            controlTv()
            vm.onConnectStateUpdated(gone)
            playHere()
            assertFalse(vm.uiState.value.isRemoteControlling)
            waitFor { handedOver.isNotEmpty() }
            assertEquals(evening.queueSongIds, handedOver.single().queueIds)
        }
        assertEquals("the third device goes on", 0, core.claims)
        assertEquals(emptyList<Any>(), core.sentCommands)
    }

    @Test
    fun theTvIsSilentWhenItComesBackWithTheMusicThatPlaysHereNow() = test {
        val phone = SoulbeetMediaRepository.shared
        app.connectController.attachCore(core)
        val listener = checkNotNull(core.capturedEventListener)
        controlTv()
        vm.onConnectStateUpdated(tvGone)
        playHere()
        waitFor { handedOver.isNotEmpty() }
        phone.updateActiveTrack("b", "Song", "", "", null, 100_000, evening.queueSongIds, 1, false, false, 0, false, null)
        phone.updatePlaybackStatus(true, false, 0, 100_000, playWhenReady = true)
        runCurrent()
        listener.onConnectStateChanged(tv())
        waitFor { core.sentCommands.toList() == listOf("tv" to FfiConnectCommand.Pause) }
    }

    @Test
    fun playHereWithNothingToBringOnlyEndsControl() = test {
        val nothing = linkedMapOf(
            "the TV has never said what it plays" to null,
            "all of it was dropped" to remoteSnapshot(listOf("x")),
        )
        SoulbeetMediaRepository.shared.addPendingDropTrackId("x")
        for ((what, shown) in nothing) {
            controlTv(shown)
            vm.onConnectStateUpdated(tvGone)
            playHere()
            runCurrent()
            assertFalse(what, vm.uiState.value.isRemoteControlling)
            assertEquals(what, BACK_HERE.takeIf { shown != null }, notice)
        }
        assertEquals("the third device goes on", 0, core.claims)
        assertTrue(handedOver.isEmpty())
    }

    @Test
    fun theLastSeenMusicStartsAtThePlaceOnTheScreen() {
        val device = device("tv", "Living room", evening, active = false)
        val music = checkNotNull(device.lastSeenMusic(positionMs = 42_000, nowMs = 5_000_000) { false })
        assertEquals(evening.copy(positionMs = 42_000uL, updatedAtMs = 5_000_000, updatedAtUnix = 5_000), music)
        assertNull(device.copy(snapshot = null).lastSeenMusic(0, 0) { false })
        assertNull(device.copy(snapshot = remoteSnapshot(emptyList())).lastSeenMusic(0, 0) { false })
    }

    private fun here(song: String?, plays: Boolean = true) =
        MediaPlaybackUiState(currentTrackId = song, isPlaying = plays, playWhenReady = plays)

    @Test
    fun onlyOneOfTheTwoGoesOnWhenTheTvComesBack() {
        fun taken() = TakenMusic().apply { take("tv", evening) }
        val pauseThere = TakenMusic.AfterReturn.PauseThere("tv")
        val pauseHere = TakenMusic.AfterReturn.PauseHere
        val back = tv()
        val loading = here("b", plays = false).copy(playWhenReady = true, isBuffering = true)
        val failed = here("b", plays = false)
            .copy(playWhenReady = true, notice = PlaybackNotice.Failed(PlaybackFailure.LOAD))
        class Case(
            val state: FfiConnectState,
            val here: MediaPlaybackUiState,
            val told: TakenMusic.AfterReturn?,
            val withPause: TakenMusic.AfterReturn?,
        )
        // What plays there, what this phone does, and what follows, also if the Pause of the server was held.
        val cases = linkedMapOf(
            "it plays here" to Case(back, here("b"), pauseThere, pauseThere),
            "it is loaded here" to Case(back, loading, pauseThere, pauseThere),
            "another song there" to Case(tv(remoteSnapshot(listOf("z"))), here("b"), null, pauseHere),
            "moved on here" to Case(back, here("other"), null, pauseHere),
            "paused here" to Case(back, here("b", plays = false), null, null),
            "failed here" to Case(back, failed, null, null),
            "the kitchen plays it" to Case(back, here("b").copy(isRemoteControlling = true), null, null),
        )
        for ((what, case) in cases) {
            for (pauseFirst in listOf(true, false)) {
                taken().run {
                    assertFalse("a third device", holdsPauseOf("pc", 1))
                    assertNull(hear(nobody, case.here, 1))
                    assertNull("no word of it yet", hear(tv(null), case.here, 1))
                    if (pauseFirst) assertTrue(holdsPauseOf("tv", 1))
                    assertEquals(what, if (pauseFirst) case.withPause else case.told, hear(case.state, case.here, 1))
                    assertNull("$what, once", hear(case.state, case.here, 1))
                    val late = !pauseFirst && case.told != null
                    assertEquals("$what, its request was already on the way", late, holdsPauseOf("tv", 1))
                    assertFalse("$what, the next one is a real one", holdsPauseOf("tv", 1))
                }
            }
        }
        taken().run {
            assertEquals(pauseThere, hear(back, here("b"), 1))
            assertNull(hear(tv(evening.copy(isPlaying = false)), here("b"), 1))
            assertFalse("it has stopped, what it plays now is new", holdsPauseOf("tv", 1))
        }
    }

    @Test
    fun aDeviceThatIsBackHasAMomentToLoadItsSong() {
        val firsts = listOf(evening.copy(isPlaying = false), remoteSnapshot(emptyList(), playing = false))
        for (first in firsts) {
            for ((after, stopped) in listOf(PLAYS_ON_WITHIN_MS - 1 to true, PLAYS_ON_WITHIN_MS to false)) {
                for (pauseFirst in listOf(true, false)) {
                    TakenMusic().run {
                        take("tv", evening)
                        assertNull(hear(tv(first), here("b"), 100))
                        assertNull(hear(tv(first), here("b"), 5_000))
                        if (pauseFirst) assertEquals(stopped, holdsPauseOf("tv", 100 + after))
                        val expected = TakenMusic.AfterReturn.PauseThere("tv").takeIf { stopped }
                        assertEquals("$after", expected, hear(tv(), here("b"), 100 + after))
                    }
                }
            }
        }
    }

    @Test
    fun theTakenMusicIsForgottenWhenItIsPausedHereOrAnotherDeviceIsControlled() {
        val paused = here("b", plays = false)
        val ways = linkedMapOf(
            "it goes on" to listOf(here("own", plays = false), here("b"), here("c")),
            "paused, then Play" to listOf(here("b"), paused, here("b")),
            "sent to the kitchen" to listOf(here("b"), paused.copy(isRemoteControlling = true), here("b")),
        )
        for ((way, seen) in ways) {
            TakenMusic().run {
                take("tv", evening)
                seen.forEach(::follow)
                assertEquals(way, way == "it goes on", hear(tv(), here("b"), 1) != null)
            }
        }
    }

    @Test
    fun aDroppedSongDoesNotComeBackWithTheMusicSeenLast() {
        val songs = listOf("a", "b", "c", "b", "d")
        fun bring(at: Int, vararg dropped: String): FfiPlaybackSnapshot? {
            val told = remoteSnapshot(songs, at).copy(
                title = "Now", queueEndless = listOf(false, false, true, false, true), queueWindowStart = 20u,
                queueTracks = songs.drop(1).map { FfiConnectQueueItem(it, "Title $it", "X", "", null, 9_000uL) },
                queueTracksOffset = 21u, starred = true, rating = 4u,
            )
            return device("tv", "Living room", told, active = false).lastSeenMusic(42_000, 1) { it in dropped }
        }
        val kept = checkNotNull(bring(2, "z"))
        assertEquals(Triple(songs, 2u, 42_000uL), Triple(kept.queueSongIds, kept.queueIndex, kept.positionMs))

        val another = checkNotNull(bring(2, "b"))
        assertEquals(listOf("a", "c", "d"), another.queueSongIds)
        assertEquals(listOf(false, true, true), another.queueEndless)
        assertEquals(Triple(1u, 21u, 2), Triple(another.queueIndex, another.queueTracksOffset, another.queueTracks.size))
        assertEquals("this song goes on", Triple("c", 42_000uL, true), Triple(another.songId, another.positionMs, another.starred))
        assertEquals(20u, checkNotNull(bring(2, "a")).queueTracksOffset)

        val current = checkNotNull(bring(2, "c", "b"))
        assertEquals(listOf("a", "d") to 1u, current.queueSongIds to current.queueIndex)
        assertEquals("d" to "Title d", current.songId to current.title)
        assertEquals(Triple(0uL, 9_000uL, true), Triple(current.positionMs, current.durationMs, current.isPlaying))
        assertEquals("nothing is known of it", null to null, current.starred to current.rating)

        val last = checkNotNull(bring(4, "d"))
        assertEquals(Triple("b", 3u, false), Triple(last.songId, last.queueIndex, last.isPlaying))
        assertNull(bring(1, "a", "b", "c", "d"))
    }

    @Test
    fun playHereLeavesOutWhatWasDroppedOnAnyDevice() = test {
        // One waits for Undo, one is gone since a while, one was dropped on a third device.
        vm.removeTrackFromQueueAction = {}
        vm.removeUpcomingTrackFromQueueAction = {}
        controlTv(remoteSnapshot(listOf("a", "b", "c", "d"), pending = true))
        vm.commitDropMutation(PendingDropAction("b", "b", null, PendingDropMode.DropDiscovery))
        vm.applyRemoteCurationPatch(FfiCurationPatch("c", null, null, dropped = true, kept = null))
        SoulbeetMediaRepository.shared.addPendingDropTrackId("a")
        vm.onConnectStateUpdated(tvGone)
        playHere()
        waitFor { handedOver.isNotEmpty() }
        assertEquals(listOf("d"), handedOver.single().queueIds)
    }

    @Test
    fun aDeviceWithAnEmptyPlayerIsControlledAgainAfterABreak() = test {
        val silent = tv(null)
        for (gone in listOf(tvGone, nobody)) {
            controlTv(shown = null)
            vm.onConnectStateUpdated(gone)
            assertEquals("Living room", vm.uiState.value.awayDevice?.name)
            vm.onConnectStateUpdated(silent)
            passes(SILENT_DEVICE_COUNTS_AFTER_MS - 1)
            vm.playQueue(listOf(song))
            runCurrent()
            assertEquals("it may still say what it plays", NOT_REACHED, notice)
            vm.onConnectStateUpdated(silent)
            passes(1)
            assertNull(vm.uiState.value.awayDevice)
            vm.dismissNotice()
            core.sentCommands.clear()
            vm.playQueue(listOf(song))
            runCurrent()
            val sent = core.sentCommands.single()
            assertEquals("tv" to listOf("m"), sent.first to (sent.second as FfiConnectCommand.LoadQueue).songIds)
            vm.switchToLocalControl()
        }
        controlTv()
        vm.onConnectStateUpdated(tvGone)
        passes(5_000)
        vm.onConnectStateUpdated(silent)
        vm.onConnectStateUpdated(tvGone)
        passes(DEVICE_RETURNS_WITHIN_MS - 1)
        assertTrue("gone again: its whole time starts new", vm.uiState.value.isRemoteControlling)
        passes(1)
        assertFalse(vm.uiState.value.isRemoteControlling)
    }

    @Test
    fun theTvIsAskedToPauseAndThisPhoneGoesOn() = limited {
        val scope = CoroutineScope(SupervisorJob() + dispatcher)
        val phone = SoulbeetMediaRepository()
        val bridge = ConnectRemoteControlTest.FakeConnectPlaybackBridge()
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
            val server = checkNotNull(core.capturedEventListener)
            controller.takeOver("tv", evening.copy(updatedAtMs = System.currentTimeMillis()), wasAway = true)
            passes(1_000)
            val played = bridge.playQueueCalls.single()
            assertEquals(evening.queueSongIds, played.tracks.map { it.id })
            assertEquals(1, played.startIndex)
            assertTrue("${played.startPositionMs}", played.startPositionMs in 10_000L..20_000L)
            assertTrue(played.autoPlay)
            phone.updateActiveTrack(
                trackId = "b", title = "b", artist = "Artist", album = "Album", coverArtId = null, durationMs = 180_000,
                queueTrackIds = evening.queueSongIds, currentIndex = 1, isPendingDiscovery = false, isStarred = false,
                userRating = 0, isOfflineCached = false, sourceLabel = null,
            )
            phone.updatePlaybackStatus(true, isBuffering = false, positionMs = 0, durationMs = 0, playWhenReady = true)

            server.onConnectEvent(FfiConnectEvent.Command("tv", FfiConnectCommand.Pause))
            repeat(2) { server.onConnectStateChanged(tv()) }
            passes(1_000)
            assertEquals(listOf("tv" to FfiConnectCommand.Pause), core.sentCommands)
            assertEquals(0, bridge.pauseCount)

            server.onConnectEvent(FfiConnectEvent.Command("tv", FfiConnectCommand.Pause))
            passes(1_000)
            assertEquals("a listener on the TV can still stop the phone", 1, bridge.pauseCount)

            fun plays(yes: Boolean) {
                phone.updatePlaybackStatus(yes, isBuffering = false, positionMs = 0, durationMs = 0, playWhenReady = yes)
                passes(1_000)
            }
            plays(false)
            controller.takeOver("tv", evening, wasAway = true)
            for (yes in listOf(true, false, true)) plays(yes)
            server.onConnectStateChanged(tv())
            passes(1_000)
            assertEquals("it was paused here meanwhile, so the TV goes on", 1, core.sentCommands.size)
        } finally {
            controller.detachAndDisconnect(core)
            scope.cancel()
        }
    }

    @Test
    fun noDecisionCountsInTheMomentControlBeginsOrEnds() = test {
        vm.onConnectStateUpdated(tv(remoteSnapshot(listOf("a", "b"))))
        vm.selectRemoteDeviceToControl("tv")
        fun press(decision: SongDecision) {
            vm.decisions.decide(checkNotNull(vm.uiState.value.playingSong), decision)
            runCurrent()
        }
        SongDecision.entries.filter { it != SongDecision.RADIO }.forEach(::press)
        assertEquals(emptyList<Any>(), vm.uiState.value.removals)
        assertEquals(emptyList<Any>(), core.enqueuedMutations)
        assertEquals(emptyList<Any>(), core.sentCommands)
        assertNull("no question about a song of the library", vm.uiState.value.songRemoval)

        passes(NEXT_SONG_LOCK_MS)
        press(SongDecision.KEEP)
        assertEquals(1, core.enqueuedMutations.size)
        passes(NEXT_SONG_LOCK_MS)

        for (end in listOf<() -> Unit>({ vm.switchToLocalControl() }, { vm.onConnectStateUpdated(tvGone); passes(DEVICE_RETURNS_WITHIN_MS) })) {
            controlTv()
            assertFalse(vm.decisions.isLocked)
            end()
            assertTrue(vm.decisions.isLocked)
        }
    }
}
