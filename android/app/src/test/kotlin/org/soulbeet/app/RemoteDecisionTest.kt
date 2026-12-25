package org.soulbeet.app

import android.app.Application
import androidx.glance.GlanceId
import androidx.glance.action.ActionParameters
import androidx.glance.action.actionParametersOf
import androidx.glance.appwidget.action.ActionCallback
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.robolectric.shadows.ShadowToast
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.widget.WidgetContextAction
import org.soulbeet.app.widget.WidgetNextAction
import org.soulbeet.app.widget.WidgetPlayPauseAction
import org.soulbeet.app.widget.WidgetPlaybackSnapshot
import org.soulbeet.app.widget.WidgetSong
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiMoveReceipt
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiRefusedDecision
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.ElsewhereAct
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SongDecisionLock.Companion.NEXT_SONG_LOCK_MS

/** Drop, Keep, the favorite, the stars and Undo while this phone controls a TV. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RemoteDecisionTest {
    private val testDispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(testDispatcher)

    private val app = ApplicationProvider.getApplicationContext<Application>()
    private lateinit var vm: MainViewModel
    private lateinit var core: ConnectRemoteControlTest.StubCoreClient

    @Before
    fun setUp() {
        vm = models.own(MainViewModel(app))
        core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        vm.queueCuts = FakeQueueCuts()
    }

    @After
    fun tearDown() {
        ControlledPlayer.show(null)
        SoulbeetApplication.setForegroundForTesting(false)
        SoulbeetMediaRepository.shared.reset()
    }

    private fun snapshot(queue: List<String>, at: Int = 0, pending: Boolean = true, playing: Boolean = true) =
        remoteSnapshot(queue, at, pending, playing)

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
        ShadowSystemClock.advanceBy(Duration.ofMillis(NEXT_SONG_LOCK_MS))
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
        assertFalse(vm.uiState.value.effectivePlayback.isPendingDiscovery)
        core.refused = listOf(FfiRefusedDecision("a", null, "a", "Artist", waitsAgain = true))
        SoulbeetApplication.setForegroundForTesting(true)
        vm.showRefusedChanges(core)
        assertTrue(vm.uiState.value.effectivePlayback.isPendingDiscovery)
    }

    @Test
    fun theHeartChangesWhatTheListenerSeesAndNotTheSongThatIsPausedHere() = controlling {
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
            assertEquals(!shown, vm.uiState.value.playback.isStarred)
        }
        assertEquals(
            listOf(FfiOutboxMutation.Unstar("a", null), FfiOutboxMutation.Star("a", null)),
            core.enqueuedMutations,
        )

        vm.switchToLocalControl()
        passes(NEXT_SONG_LOCK_MS)
        SoulbeetMediaRepository.shared.updateActiveTrack(
            trackId = "a", title = "a", artist = "Artist", album = "Album", coverArtId = null,
            durationMs = 180_000L, queueTrackIds = listOf("a"), currentIndex = 0,
            isPendingDiscovery = false, isStarred = false, userRating = 0, isOfflineCached = false, sourceLabel = null,
        )
        vm.updateUiStateForTest { it.copy(playback = SoulbeetMediaRepository.shared.playbackState.value) }
        press(SongDecision.FAVORITE)
        runCurrent()
        assertTrue("the song that plays here again", vm.uiState.value.playback.isStarred)
        assertEquals(FfiOutboxMutation.Star("a", null), core.enqueuedMutations.last())
        assertEquals(3, core.enqueuedMutations.size)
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
                FfiConnectCommand.EnqueueNext(listOf("later"), null),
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
                    "tv" to FfiConnectCommand.EnqueueNext(listOf("a"), takenOut = 2u),
                ),
                sent,
            )
            assertEquals("Restored “a”", notice?.message)
            passes(20_000)
            assertEquals("the server hears nothing", emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
        }
    }

    /** Songs that are still looked up for an earlier press must not replace the queue then. */
    @Test
    fun aDropOnTheTvAndItsUndoAreAChoiceOfMusic() = controlling {
        controlTv(snapshot(listOf("a", "b")))
        val before = vm.musicChoice()
        press(SongDecision.DROP)
        val dropped = vm.musicChoice()
        assertNotEquals(before, dropped)
        runCurrent()
        undo()
        assertNotEquals(dropped, vm.musicChoice())
        runCurrent()
    }

    @Test
    fun aMoveIsAChoiceOfMusicAndOnlyItsAnswerBringsTheControls() = controlling {
        val music = snapshot(listOf("a", "b"), pending = false)
        controlTv(music)
        val before = vm.musicChoice()
        vm.transferPlaybackToDevice("pc")
        runCurrent()
        assertNotEquals(before, vm.musicChoice())
        val (target, moved, id) = core.moves.single()
        assertEquals("pc" to listOf("a", "b"), target to moved.queueSongIds)

        val moves = vm.connectController.moves
        moves.heard("pc", music.copy(receipt = FfiMoveReceipt(checkNotNull(id), settled = false)))
        passes(5_000)
        assertEquals("tv", vm.uiState.value.controlledDeviceId)
        moves.heard("pc", music.copy(receipt = FfiMoveReceipt(id, settled = true)))
        // The controller lives longer than a screen and counts on a real clock.
        waitFor { vm.uiState.value.controlledDeviceId == "pc" }
        assertNull(vm.deviceMove.value)
    }

    @Test
    fun aPressAfterTheMoveCountsMoreThanALateAnswer() = controlling {
        val music = snapshot(listOf("a", "b"), pending = false)
        controlTv(music)
        vm.transferPlaybackToDevice("pc")
        runCurrent()
        vm.playQueueIndex(1)
        runCurrent()
        val id = checkNotNull(core.moves.single().third)
        vm.connectController.moves.heard("pc", music.copy(receipt = FfiMoveReceipt(id, settled = true)))
        passes(MOVE_SHOWN_MS)
        assertEquals("tv", vm.uiState.value.controlledDeviceId)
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
            assertEquals("“a” is back in Discover", notice?.message)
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
        assertEquals("“Elsewhere” is back in Discover", notice?.message)
    }

    private val offline = FfiConnectState(false, emptyList(), null, emptyMap())

    @Test
    fun theTvStaysControlledThroughABreakAndNothingIsDecidedMeanwhile() = controlling {
        core.oneStarKnown = true
        vm.updateUiStateForTest {
            it.copy(playback = MediaPlaybackUiState(currentTrackId = "mine", isPendingDiscovery = true))
        }
        controlTv(snapshot(listOf("a", "b")))
        val pc = device("pc", "Studio", null)
        for (gone in listOf(offline, online(), online(pc.copy(isActive = true)), null)) {
            vm.onConnectStateUpdated(gone)
            val before = vm.uiState.value
            assertTrue(before.isRemoteControlling)
            assertEquals("Living room", before.awayDevice?.name)
            assertEquals("a", song.trackId)
            assertTrue(before.isDecisionOff(song))
            for (decision in SongDecision.entries - SongDecision.RADIO) {
                vm.dismissNotice()
                press(decision)
                runCurrent()
                assertEquals("$decision", "Couldn’t reach Living room. Nothing was changed.", notice?.message)
                passes(NEXT_SONG_LOCK_MS)
            }
            for (stars in listOf(4, 1)) {
                vm.dismissNotice()
                vm.rateTrack("a", stars)
                assertEquals("$stars stars", "Couldn’t reach Living room. Nothing was changed.", notice?.message)
            }
            assertEquals("no star waits for Undo", null, vm.uiState.value.undoNotice)
            vm.skipNext()
            vm.seekTo(90_000)
            vm.setRemoteVolume(0.1f)
            vm.toggleRemoteMute()
            vm.setEndlessEnabled(true)
            vm.removeQueueItemAt(1)
            vm.enqueueTracksNext(listOf(sampleTrack("later", "Later", "Artist")))
            runCurrent()
            val after = vm.uiState.value
            assertEquals("nothing moved", before.effectivePlayback, after.effectivePlayback)
            assertEquals(before.effectiveRemoteVolume, after.effectiveRemoteVolume)
            assertEquals(before.effectiveRemoteMuted, after.effectiveRemoteMuted)
            assertEquals(emptyList<Any>(), after.removals)
            assertTrue(notice?.isError == true)
        }
        assertEquals(emptyList<Any>(), sent)
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)

        tvShows(snapshot(listOf("a", "b")))
        assertEquals(null, vm.uiState.value.awayDevice)
        press(SongDecision.DROP)
        runCurrent()
        assertEquals(listOf("tv" to FfiConnectCommand.RemoveFromQueue(0u, "a")), sent)
    }

    @Test
    fun aTvThatGoesAwayDuringTheFiveSecondsChangesNothingAboutOneStar() = controlling {
        core.oneStarKnown = true
        for (undone in listOf(false, true)) {
            val id = "taken-back-$undone"
            playInPlayer(id, "Moth Lantern", rating = 3)
            runCurrent()
            assertEquals(3, vm.uiState.value.playback.userRating)
            controlTv(snapshot(listOf(id), pending = false))
            vm.rateTrack(id, 1)
            runCurrent()
            val undo = checkNotNull(vm.uiState.value.undoNotice)
            passes(2_000)
            vm.onConnectStateUpdated(offline)
            assertEquals("Undo stays while the TV is away", undo, vm.uiState.value.undoNotice)
            if (undone) vm.undo(undo.key)
            passes(8_000)
            waitFor { vm.uiState.value.run { undoNotice == null && waitingOneStars.isEmpty() } }
            passes(8_000)
            val stored = core.enqueuedMutations.map { it as FfiOutboxMutation.Rate }.map { it.songId to it.rating.toInt() }
            assertEquals(listOf("taken-back-false" to 1), stored)
            assertEquals("the player that waits here", if (undone) 3 else 1, vm.uiState.value.playback.userRating)
        }
    }

    @Test
    fun theTvStaysOnTheScreenWhenTheBreakIsSeenBeforeItIsHeard() = controlling {
        controlTv(snapshot(listOf("a")))
        vm.updateUiStateForTest { it.copy(connectState = offline) }
        vm.onConnectStateUpdated(offline)
        assertEquals("Living room", vm.uiState.value.awayDevice?.name)
        assertEquals("a", song.trackId)
    }

    @Test
    fun aTvThatIsBackIsStillAwayUntilItSaysWhatItPlays() = controlling {
        controlTv(snapshot(listOf("a", "b")))
        val pc = device("pc", "Studio", null)
        vm.onConnectStateUpdated(online(pc))
        val before = vm.uiState.value
        passes(DEVICE_RETURNS_WITHIN_MS - 1)

        val silent = online(device("tv", "Living room", null), pc)
        vm.onConnectStateUpdated(silent)
        passes(SILENT_DEVICE_COUNTS_AFTER_MS - 1)
        val meanwhile = vm.uiState.value
        assertEquals("the same song stays", before.effectivePlayback, meanwhile.effectivePlayback)
        assertEquals("Living room", meanwhile.awayDevice?.name)
        assertTrue(meanwhile.isDecisionOff(song))
        assertTrue("it is in the list, so control does not end", meanwhile.isRemoteControlling)

        tvShows(snapshot(listOf("a", "b")))
        assertEquals(null, vm.uiState.value.awayDevice)
        assertFalse(vm.uiState.value.isDecisionOff(song))

        // One that never played has nothing to say, and is no device that is away.
        vm.selectRemoteDeviceToControl("pc")
        vm.onConnectStateUpdated(silent)
        assertEquals(null, vm.uiState.value.awayDevice)
        assertEquals("pc", vm.uiState.value.controlledDevice?.deviceId)
    }

    @Test
    fun aDeletionAskedAboutBeforeTheBreakIsNotConfirmedDuringIt() = controlling {
        val asked = DeleteGuardPreviewUi(
            songId = "a", trackTitle = "a", trackArtist = "Artist", isPendingDiscovery = false,
            discoveryTrackId = null, canDelete = true, soleOwner = true, otherListeners = emptyList(),
            ownPlaylists = emptyList(), blockReason = null,
        )
        val shown = snapshot(listOf("a", "b"), pending = false)
        controlTv(shown)
        vm.onConnectStateUpdated(offline)
        vm.confirmGuardedRemoval(asked)
        runCurrent()
        assertEquals("Couldn’t reach Living room. Nothing was changed.", notice?.message)
        assertEquals(emptyList<Any>(), vm.uiState.value.removals)

        tvShows(shown)
        vm.confirmGuardedRemoval(asked)
        assertEquals(listOf("a"), vm.uiState.value.removals.map { it.trackId })
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
    }

    @Test
    fun aSongThatDoesNotPlayThereCanStillBeDecided() = controlling {
        controlTv(snapshot(listOf("a")))
        vm.onConnectStateUpdated(offline)
        vm.decisions.decide(DecisionSong("elsewhere", "Elsewhere", isDiscovery = true), SongDecision.KEEP)
        runCurrent()
        assertEquals(listOf<FfiOutboxMutation>(FfiOutboxMutation.Keep("elsewhere", null, null)), core.enqueuedMutations)
    }

    @Test
    fun controlEndsWhenTheTvStaysAwayWhileThePhoneIsConnected() = controlling {
        controlTv(snapshot(listOf("a")))
        vm.onConnectStateUpdated(offline)
        passes(10 * DEVICE_RETURNS_WITHIN_MS)
        assertTrue("the phone itself was away", vm.uiState.value.isRemoteControlling)

        vm.onConnectStateUpdated(online())
        passes(DEVICE_RETURNS_WITHIN_MS - 1)
        tvShows(snapshot(listOf("a")))
        vm.onConnectStateUpdated(online())
        passes(DEVICE_RETURNS_WITHIN_MS - 1)
        assertTrue("it came back in between", vm.uiState.value.isRemoteControlling)
        passes(1)
        assertFalse(vm.uiState.value.isRemoteControlling)
        assertEquals("Living room disconnected. You’re back on this device.", notice?.message)
    }

    @Test
    fun aPressOnPlaySaysThatTheTvIsAwayAndPlaysHereOnceItIsGone() = controlling {
        passes(1)
        vm.phoneQueueChecked = true
        // Another device plays and becomes the active one as soon as the TV leaves.
        val others = online(device("pc", "Studio", snapshot(listOf("c")))).copy(activeDeviceId = "pc")
        val album = listOf(sampleTrack("b", "Later", "Artist"))
        val chosen = PlaybackOrigin.Playlist("evening")
        controlTv(snapshot(listOf("a")))
        vm.onConnectStateUpdated(others)
        repeat(2) {
            passes(5_000)
            vm.playQueue(album, origin = chosen)
            runCurrent()
            assertEquals("Couldn’t reach Living room. Nothing was changed.", notice?.message)
        }

        passes(DEVICE_RETURNS_WITHIN_MS - 10_000)
        assertEquals("Living room disconnected. You’re back on this device.", notice?.message)
        vm.onConnectStateUpdated(others)
        assertFalse("nothing else takes over", vm.uiState.value.isRemoteControlling)
        vm.playQueue(album, origin = chosen)
        runCurrent()
        assertEquals("it plays here", chosen, vm.uiState.value.playbackOrigin)
        assertEquals(emptyList<Any>(), sent)
    }

    @Test
    @Config(qualifiers = "de")
    fun trackRadioIsRefusedInTheLanguageOfTheListener() = controlling {
        controlTv(snapshot(listOf("a")))
        vm.startTrackRadio()
        assertEquals("Wechsle zu diesem Handy, um das Titel-Radio zu starten", notice?.message)
    }

    @Test
    fun theListenerCanLeaveATvThatIsAway() = controlling {
        for (leave in listOf<() -> Unit>({ vm.switchToLocalControl() }, { vm.selectRemoteDeviceToControl("pc") })) {
            controlTv(snapshot(listOf("a")))
            vm.onConnectStateUpdated(online(device("pc", "Studio", snapshot(listOf("c")))))
            passes(DEVICE_RETURNS_WITHIN_MS / 2)
            leave()
            val left = vm.uiState.value
            assertEquals(null, left.awayDevice)
            assertTrue(left.controlledDeviceId != "tv")
            passes(DEVICE_RETURNS_WITHIN_MS)
            assertEquals("no late end of the next device", left.controlledDeviceId, vm.uiState.value.controlledDeviceId)
        }
    }

    @Test
    fun aDropThatCannotReachTheTvDropsNothingAndSaysSo() = controlling {
        core.onSendCommand = { error("closed") }
        controlTv(snapshot(listOf("a", "b", "a")))
        press(SongDecision.DROP)
        runCurrent()
        assertEquals("Couldn’t reach Living room. Nothing was changed.", notice?.message)
        assertEquals(emptyList<Any>(), vm.uiState.value.removals)
        assertEquals(null, vm.uiState.value.undoNotice)
        assertFalse("it can be decided again", vm.uiState.value.isDecisionOff(song))
        passes(20_000)
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)

        core.onSendCommand = {}
        press(SongDecision.DROP)
        passes(5_000)
        waitFor { core.enqueuedMutations.isNotEmpty() }
        assertEquals(listOf<FfiOutboxMutation>(FfiOutboxMutation.Drop("a", null, false)), core.enqueuedMutations)
    }

    @Test
    fun aDropWaitsForACommandThatIsStillOnItsWay() = controlling {
        core.onSendCommand = { delay(30_000); error("closed") }
        controlTv(snapshot(listOf("a", "b")))
        press(SongDecision.DROP)
        passes(20_000)
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
        passes(10_000)
        assertEquals(emptyList<Any>(), vm.uiState.value.removals)
        assertEquals("Couldn’t reach Living room. Nothing was changed.", notice?.message)
        passes(20_000)
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
    }

    @Test
    fun aSongThisPhoneDoesNotKnowShowsTheHeartAndTheStarsOfTheTv() = controlling {
        controlTv(snapshot(listOf("a"), pending = false).copy(starred = true, rating = 4u))
        runCurrent()
        assertTrue(vm.uiState.value.effectivePlayback.isStarred)
        assertEquals(4, vm.uiState.value.effectivePlayback.userRating)

        press(SongDecision.FAVORITE)
        runCurrent()
        assertFalse(vm.uiState.value.effectivePlayback.isStarred)
        assertEquals("the stars stay", 4, vm.uiState.value.effectivePlayback.userRating)
        assertEquals(listOf<FfiOutboxMutation>(FfiOutboxMutation.Unstar("a", null)), core.enqueuedMutations)

        controlTv(snapshot(listOf("b"), pending = false).copy(starred = true, rating = 2u))
        runCurrent()
        vm.rateTrack("b", 5)
        runCurrent()
        assertTrue("the heart stays", vm.uiState.value.effectivePlayback.isStarred)
        assertEquals(5, vm.uiState.value.effectivePlayback.userRating)

        // An older device does not say.
        controlTv(snapshot(listOf("c"), pending = false))
        runCurrent()
        assertFalse(vm.uiState.value.effectivePlayback.isStarred)
    }

    @Test
    fun theStarsStayWhenTheLibraryHereAnswersLateThatItDoesNotKnowTheSong() = controlling {
        controlTv(snapshot(listOf("b"), pending = false).copy(starred = true, rating = 2u))
        runCurrent()
        vm.rateTrack("b", 5)
        runCurrent()
        fun shown(answer: FfiTrack?) = vm.uiState.value.withLibraryAnswer(answer, null, emptyList()).effectivePlayback
        assertEquals(5, shown(null).userRating)
        assertTrue(shown(null).isStarred)
        assertEquals("the library knows it", 3, shown(sampleTrack("b", "b", "Artist").copy(userRating = 3L)).userRating)

        tvShows(snapshot(listOf("c"), pending = false))
        assertNull("the details of the song before", vm.uiState.value.withLibraryAnswer(null, null, emptyList()).remoteTrackDetails)
    }

    @Test
    fun thisPhoneTellsOtherDevicesAboutTheHeartAndTheStars() {
        fun told(playback: MediaPlaybackUiState) =
            buildPlaybackSnapshotFromState(playback, 0L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF)
        val loved = told(MediaPlaybackUiState(currentTrackId = "a", isStarred = true, userRating = 3))
        assertEquals(true, loved.starred)
        assertEquals(3u.toUByte(), loved.rating)
        val plain = told(MediaPlaybackUiState(currentTrackId = "a"))
        assertEquals(false, plain.starred)
        assertEquals(0u.toUByte(), plain.rating)
        assertEquals("nothing plays", null, told(MediaPlaybackUiState()).starred)
    }

    @Test
    fun aRowOfTheQueueStillMeansItsSongAfterAnotherDeviceDroppedOne() = controlling {
        controlTv(snapshot(listOf("a", "b", "c")))
        runCurrent()
        vm.applyRemoteCurationPatch(FfiCurationPatch("a", null, null, dropped = true, kept = null))
        assertEquals(listOf("a", "b", "c"), vm.uiState.value.effectiveQueueEntries.map { it.track.id })
        vm.removeQueueItemAt(1)
        runCurrent()
        assertEquals(listOf("tv" to FfiConnectCommand.RemoveFromQueue(1u, "b")), sent)
    }

    private suspend fun pressWidget(action: ActionCallback, vararg song: ActionParameters.Pair<out Any>) =
        action.onAction(app, object : GlanceId {}, actionParametersOf(*song))

    @Test
    fun theWidgetShowsAndMovesTheTv() = controlling {
        val here = MediaPlaybackUiState(currentTrackId = "mine", title = "mine", isPendingDiscovery = true)
        assertEquals("mine", SoulbeetWidgetUpdater.shownPlayback(here, ControlledPlayer.current.value)?.title)
        controlTv(snapshot(listOf("a", "b"), pending = false))
        runCurrent()
        val shown = checkNotNull(SoulbeetWidgetUpdater.shownPlayback(here, ControlledPlayer.current.value))
        val widget = SoulbeetWidgetUpdater.mapPlaybackState(shown, isSignedIn = true)
        assertEquals("a", widget.trackId)
        assertEquals("Living room", widget.deviceName)
        assertTrue(widget.isPlaying)

        pressWidget(WidgetNextAction())
        pressWidget(WidgetPlayPauseAction())
        runCurrent()
        assertEquals(listOf(FfiConnectCommand.Next, FfiConnectCommand.Pause), sent.map { it.second })

        vm.switchToLocalControl()
        runCurrent()
        assertEquals("mine", SoulbeetWidgetUpdater.shownPlayback(here, ControlledPlayer.current.value)?.title)
        assertNull(
            "nobody knows yet what plays there",
            SoulbeetWidgetUpdater.shownPlayback(here.copy(isRemoteControlling = true), null),
        )
    }

    @Test
    fun theNotificationShowsAndControlsTheTvAndNeverSaysThatItPlaysWhileItIsAway() = controlling {
        var pressed: (suspend () -> Unit)? = null
        fun shown() = checkNotNull(ControlledPlayer.current.value?.inNotification(app.resources) { pressed = it })
        controlTv(snapshot(listOf("a", "b"), pending = false))
        runCurrent()
        assertEquals("a", shown().song.currentTrackId)
        assertTrue(shown().line, shown().line.startsWith("Playing on Living room"))
        for (act in listOf(ElsewhereAct.Play(false), ElsewhereAct.Previous, ElsewhereAct.Next, ElsewhereAct.SeekTo(9_000L), ElsewhereAct.Volume(0.3f))) {
            shown().act(act)
            checkNotNull(pressed)()
        }
        runCurrent()
        assertEquals(
            listOf(
                FfiConnectCommand.Pause, FfiConnectCommand.Previous, FfiConnectCommand.Next,
                FfiConnectCommand.Seek(9_000uL), FfiConnectCommand.SetVolume(0.3f),
            ),
            sent.map { it.second },
        )

        vm.onConnectStateUpdated(FfiConnectState(false, emptyList(), null, emptyMap()))
        runCurrent()
        assertEquals("Reconnecting to Living room…", shown().line.substringBefore(" · "))
        assertFalse(shown().song.isPlaying)
        val saved = ControlledPlayer("tv", MediaPlaybackUiState(isPlaying = true), {}, {}, { _, _ -> })
        assertNull("nobody has heard from it yet", saved.inNotification(app.resources) {})
    }

    @Test
    fun theWidgetDecidesAboutTheSongThatPlaysThere() = controlling {
        controlTv(snapshot(listOf("a", "b")))
        runCurrent()
        val pending = WidgetSong.PENDING to true
        pressWidget(WidgetContextAction(), WidgetSong.TRACK_ID to "mine", pending)
        pressWidget(WidgetContextAction(), WidgetSong.TRACK_ID to "b", pending)
        passes(NEXT_SONG_LOCK_MS)
        assertTrue("another song is left alone", core.enqueuedMutations.isEmpty())

        pressWidget(WidgetContextAction(), WidgetSong.TRACK_ID to "a", pending)
        pressWidget(WidgetContextAction(), WidgetSong.TRACK_ID to "a", pending)
        waitFor { core.enqueuedMutations.isNotEmpty() }
        passes(NEXT_SONG_LOCK_MS)
        val keep = FfiOutboxMutation.Keep("a", discoveryTrackId = null, targetFolderId = null)
        assertEquals(listOf<FfiOutboxMutation>(keep), core.enqueuedMutations)
        assertTrue(sent.isEmpty())
        assertFalse(checkNotNull(ControlledPlayer.current.value).playback.isPendingDiscovery)

        vm.onConnectStateUpdated(FfiConnectState(false, emptyList(), null, emptyMap()))
        runCurrent()
        assertEquals("a", ControlledPlayer.current.value?.playback?.currentTrackId)
        pressWidget(WidgetNextAction())
        pressWidget(WidgetContextAction(), WidgetSong.TRACK_ID to "a", WidgetSong.STARRED to false)
        passes(NEXT_SONG_LOCK_MS)
        assertTrue("nothing goes to a device that is away", sent.isEmpty())
        assertEquals(1, core.enqueuedMutations.size)
    }

    @Test
    fun theHeartOfASeasonalSongOnTheTvSaysThatItJoinsTheLibrary() = controlling {
        fun shown() = checkNotNull(ControlledPlayer.current.value?.inNotification(app.resources) {}).song
        controlTv(snapshot(listOf("a", "b"), pending = false))
        vm.updateUiStateForTest {
            it.copy(remoteTrackDetails = sampleTrack("a", "a", "Artist").copy(isDiscovery = true, isSeasonal = true))
        }
        runCurrent()
        assertTrue("the notification names the heart after it", shown().isSeasonal && !shown().isPendingDiscovery)

        pressWidget(WidgetContextAction(), WidgetSong.TRACK_ID to "a", WidgetSong.SEASONAL to true)
        passes(NEXT_SONG_LOCK_MS)
        assertEquals("a", (core.enqueuedMutations.single() as FfiOutboxMutation.Star).songId)
        assertEquals("Added to favorites and your library", ShadowToast.getTextOfLatestToast())
        assertTrue(shown().isStarred)
    }

    private fun seasonalPick() = FfiDiscoveryTrack(
        id = "mix-a", songId = "a", artist = "artist", title = "title", album = null, folderPath = null,
        profileSlug = "Seasonal:winter_holiday", mixSlug = "winter_holiday", status = "pending",
        createdAt = null, expiresAt = null, reasonJson = null, excludeFromCoreTaste = false, updatedAt = 0L,
    )

    @Test
    fun anOverlappingLibraryRefreshStillAppliesTheRemotePromotion() = controlling {
        controlTv(snapshot(listOf("a", "b"), pending = true))
        runCurrent()
        core.waitingPicks = listOf(seasonalPick())
        vm.refreshLibrarySnapshot(afterSync = true)
        runCurrent()
        assertTrue(song.isSeasonal)
        core = ConnectRemoteControlTest.StubCoreClient(tracks = mapOf("a" to sampleTrack("a", "title", "artist")))
        val readStarted = CompletableDeferred<Unit>()
        val finish = CompletableDeferred<Unit>()
        vm.coreClientProvider = {
            object : CoreClient by core {
                override suspend fun listDiscoveryTriage(pendingOnly: Boolean): List<FfiDiscoveryTrack> {
                    if (readStarted.complete(Unit)) finish.await()
                    return emptyList()
                }
            }
        }
        val completedEvent = launch { vm.refreshLibrarySnapshot(afterSync = true) }
        readStarted.await()
        vm.refreshLibrarySnapshot()
        finish.complete(Unit)
        completedEvent.join()
        runCurrent()
        assertFalse("a second refresh lost the promotion", song.isSeasonal || song.isDiscovery)
    }

    @Test
    fun aDroppedSongRejectsAStaleFavoriteWithTheScreenClosed() = controlling {
        vm.viewModelScope.cancel()
        runCurrent()
        val tv = online(device("tv", "Living room", snapshot(listOf("a", "b"), pending = true)))
        val controlled = ControlledDevice(
            context = null, repository = SoulbeetMediaRepository.shared, core = { core },
            room = { tv }, connectState = { tv }, left = LeftDevices(), ownDeviceId = { "phone" },
            names = { DeviceNames(emptyList()) }, scope = this,
        )
        ControlledPlayer.show(ControlledPlayer("tv", MediaPlaybackUiState(), {}, {}, { _, _ -> }))
        fun playback() = checkNotNull(ControlledPlayer.current.value).playback
        controlled.heard(tv)
        runCurrent()
        assertTrue(playback().isPendingDiscovery)
        core.waitingPicks = listOf(seasonalPick())
        controlled.synced()
        runCurrent()
        assertTrue(playback().isSeasonal && !playback().isPendingDiscovery)
        core.waitingPicks = emptyList()
        controlled.heard(FfiCurationPatch("a", null, null, dropped = true, kept = null))
        controlled.synced()
        runCurrent()
        controlled.heard(tv)
        runCurrent()
        val current = checkNotNull(ControlledPlayer.current.value)
        if (current.playback.currentTrackId == "a") {
            current.decide(DecisionSong.of(current.playback), SongDecision.FAVORITE)
        }
        runCurrent()
        assertTrue("sent=${core.enqueuedMutations}", core.enqueuedMutations.isEmpty())
    }

    @Test
    fun aRemotePromotionCanArriveBeforeTheLibraryTrack() = controlling {
        controlTv(snapshot(listOf("a", "b"), pending = true))
        runCurrent()
        core.waitingPicks = listOf(seasonalPick())
        vm.refreshLibrarySnapshot(afterSync = true)
        runCurrent()
        assertTrue(song.isSeasonal)
        // The server reports a promotion but getSong has not succeeded yet.
        core.waitingPicks = emptyList()
        vm.refreshLibrarySnapshot(afterSync = true)
        runCurrent()
        assertTrue("the track is still being indexed", song.isSeasonal && !song.isDiscovery)
        core = ConnectRemoteControlTest.StubCoreClient(tracks = mapOf("a" to sampleTrack("a", "title", "artist")))
        vm.refreshLibrarySnapshot(afterSync = true)
        runCurrent()
        assertEquals("a", song.trackId)
        assertFalse(song.isSeasonal || song.isDiscovery)
        assertFalse("a kept song should accept decisions once indexed", vm.uiState.value.isDecisionOff(song))
    }

    @Test
    fun aSyncCorrectsTheOldRemoteButtonsWithTheAppClosed() = controlling {
        vm.viewModelScope.cancel()
        runCurrent()
        val tv = online(device("tv", "Living room", snapshot(listOf("a", "b"), pending = true)))
        val controlled = ControlledDevice(
            context = null, repository = SoulbeetMediaRepository.shared, core = { core },
            room = { tv }, connectState = { tv }, left = LeftDevices(), ownDeviceId = { "phone" },
            names = { DeviceNames(emptyList()) }, scope = this,
        )
        ControlledPlayer.show(ControlledPlayer("tv", MediaPlaybackUiState(), {}, {}, { _, _ -> }))
        fun playback() = checkNotNull(ControlledPlayer.current.value).playback
        controlled.heard(tv)
        runCurrent()
        assertTrue(playback().isPendingDiscovery)
        core.waitingPicks = listOf(seasonalPick())
        controlled.synced()
        runCurrent()
        assertTrue(playback().isSeasonal && !playback().isPendingDiscovery)
        core = ConnectRemoteControlTest.StubCoreClient(tracks = mapOf("a" to sampleTrack("a", "title", "artist")))
        controlled.synced()
        runCurrent()
        controlled.heard(tv)
        runCurrent()
        assertFalse(playback().isSeasonal || playback().isPendingDiscovery)
    }

    @Test
    fun aSeasonalRowIsEnoughBeforeTheRemoteTrackArrives() = controlling {
        controlTv(snapshot(listOf("a", "b"), pending = true))
        runCurrent()
        core.waitingPicks = listOf(seasonalPick())
        vm.refreshLibrarySnapshot(afterSync = true)
        runCurrent()
        assertTrue("shown=$song", song.isSeasonal && !song.isDiscovery)

        core = ConnectRemoteControlTest.StubCoreClient(tracks = mapOf("a" to sampleTrack("a", "title", "artist")))
        vm.refreshLibrarySnapshot(afterSync = true)
        tvShows(snapshot(listOf("a", "b"), pending = true))
        runCurrent()
        assertFalse("already kept even if the device repeats the old state", song.isSeasonal || song.isDiscovery)
    }

    /** An app from before seasonal songs left the triage still says that they wait. */
    @Test
    fun aSeasonalSongOnAnOlderAppIsNotOfferedForADecision() = controlling {
        val seasonal = sampleTrack("a", "a", "Artist").copy(isDiscovery = true, isSeasonal = true)
        core = ConnectRemoteControlTest.StubCoreClient(tracks = mapOf("a" to seasonal))
        controlTv(snapshot(listOf("a", "b"), pending = true))
        vm.updateUiStateForTest { it.copy(remoteTrackDetails = seasonal) }
        runCurrent()
        assertTrue(song.isSeasonal && !song.isDiscovery)
        val notified = checkNotNull(ControlledPlayer.current.value).playback
        assertTrue(notified.isSeasonal && !notified.isPendingDiscovery)

        ViewModelStore().apply { put("screen", vm) }.clear()
        runCurrent()
        val closed = checkNotNull(ControlledPlayer.current.value).playback
        assertTrue("with the app closed", closed.isSeasonal && !closed.isPendingDiscovery)
    }

    @Test
    fun theWidgetGoesOnWithTheTvWhenTheAppIsClosed() = controlling {
        controlTv(snapshot(listOf("a", "b")))
        runCurrent()
        ViewModelStore().apply { put("screen", vm) }.clear()
        runCurrent()
        assertEquals("a", ControlledPlayer.current.value?.playback?.currentTrackId)
        assertTrue(SoulbeetMediaRepository.shared.playbackState.value.isRemoteControlling)

        for (isThere in listOf(true, false)) {
            vm = models.own(MainViewModel(app))
            runCurrent()
            assertEquals("until the devices are known", "tv", ControlledPlayer.current.value?.deviceId)
            val pc = device("pc", "Studio", null)
            vm.onConnectStateUpdated(if (isThere) online(device("tv", "Living room", snapshot(listOf("a", "b"))), pc) else online(pc))
            runCurrent()
            assertEquals(isThere, vm.uiState.value.controlledDeviceId == "tv")
            assertEquals(isThere, ControlledPlayer.current.value != null)
            assertEquals(isThere, SoulbeetMediaRepository.shared.playbackState.value.isRemoteControlling)
            ViewModelStore().apply { put("screen", vm) }.clear()
            runCurrent()
        }
    }

    @Test
    fun aDeviceThatWasLeftWhileTheAppWasClosedDoesNotTakeThePhoneBack() = controlling {
        val there = snapshot(listOf("a", "b"))
        controlTv(there)
        runCurrent()
        ViewModelStore().apply { put("screen", vm) }.clear()
        runCurrent()
        (app as SoulbeetApplication).connectController.controlled.playsHere()
        assertNull(ControlledPlayer.current.value)

        vm = models.own(MainViewModel(app))
        runCurrent()
        vm.onConnectStateUpdated(online(device("tv", "Living room", there)))
        runCurrent()
        assertNull(vm.uiState.value.controlledDeviceId)
    }

    @Test
    fun aSongFromTheOtherDeviceDoesNotStayOnTheWidget() {
        val nothing = WidgetPlaybackSnapshot(isSignedIn = true)
        val there = nothing.copy(trackId = "a", title = "a", deviceName = "Living room")
        fun next(before: WidgetPlaybackSnapshot) =
            SoulbeetWidgetUpdater.resolveMergedSnapshot(before, nothing, preserveTrackIfEmpty = true).trackId
        assertEquals("", next(there))
        assertEquals("a", next(there.copy(deviceName = "")))
    }
}
