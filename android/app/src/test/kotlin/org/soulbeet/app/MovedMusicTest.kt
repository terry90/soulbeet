package org.soulbeet.app

import android.app.Application
import android.content.Context
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import java.time.Duration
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
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiMoveReceipt
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.SoulbeetMediaRepository

/** The music leaves this phone and comes back, with the view model and the controller of the app. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class MovedMusicTest {
    private val dispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val player = SoulbeetMediaRepository.shared
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private val cuts = FakeQueueCuts()
    private lateinit var vm: MainViewModel

    private val phone get() = vm.uiState.value.config.deviceId
    private val controlled get() = vm.uiState.value.controlledDeviceId
    private val open get() = vm.deviceMove.value

    @Before
    fun setUp() {
        player.reset()
        vm = open()
    }

    @After
    fun tearDown() {
        ControlledPlayer.show(null)
        player.reset()
    }

    private fun open() = models.own(MainViewModel(app)).also {
        it.coreClientProvider = { core }
        it.ioDispatcher = dispatcher
        it.queueCuts = cuts
    }

    private fun withPhone(body: TestScope.() -> Unit) = runTest(dispatcher) {
        try {
            waitFor { phone.isNotBlank() && !vm.uiState.value.isBooting }
            vm.connectController.attachCore(core)
            body()
        } finally {
            vm.viewModelScope.cancel()
        }
    }

    /** The controller lives longer than a screen and works on real threads. */
    private fun TestScope.waitFor(what: () -> Boolean) {
        val end = System.nanoTime() + 5_000_000_000
        runCurrent()
        while (!what() && System.nanoTime() < end) {
            Thread.sleep(5)
            runCurrent()
        }
        assertTrue(what())
    }

    private fun TestScope.settles() = repeat(20) {
        Thread.sleep(5)
        runCurrent()
    }

    private fun holds(vararg queue: String, playing: Boolean = false) {
        player.updateActiveTrack(
            queue[0], queue[0], "Artist", "Album", null, 180_000L, queue.toList(), 0,
            isPendingDiscovery = false, isStarred = false, userRating = 0, isOfflineCached = false, sourceLabel = null,
        )
        says(isPlaying = playing, playWhenReady = playing)
    }

    private fun says(isPlaying: Boolean = false, isBuffering: Boolean = false, playWhenReady: Boolean = false) =
        player.updatePlaybackStatus(isPlaying, isBuffering, 45_000L, 180_000L, playWhenReady = playWhenReady)

    private val own get() = vm.connectController.buildLocalPlaybackSnapshot()

    private fun device(id: String, music: FfiPlaybackSnapshot?, active: Boolean = false) =
        FfiConnectDevice(id, if (id == phone) "Phone" else "Studio", FfiDevicePlatform.WEB, active, 1_000L, music)

    private fun TestScope.hears(vararg devices: FfiConnectDevice) {
        val active = devices.firstOrNull { it.isActive }?.deviceId
        checkNotNull(core.capturedEventListener)
            .onConnectStateChanged(FfiConnectState(true, devices.toList(), active, emptyMap()))
        settles()
    }

    private fun FfiPlaybackSnapshot.answers(moveId: String?) =
        copy(receipt = FfiMoveReceipt(checkNotNull(moveId), settled = true))

    /** The song that plays here goes to the studio. What was sent, and the id of the move. */
    private fun TestScope.leaves(): Pair<FfiPlaybackSnapshot, String?> {
        hears(device(phone, own, active = true), device("pc", null))
        vm.transferPlaybackToDevice("pc")
        settles()
        says()
        waitFor { core.moves.isNotEmpty() }
        settles()
        return core.moves.single().let { (_, sent, id) -> sent to id }
    }

    @Test
    fun theMusicLeavesWhenItIsSilentHereAndTheControlsFollowTheAnswer() = withPhone {
        val plays = listOf(
            { says(isPlaying = true, playWhenReady = true) },
            { says(isBuffering = true, playWhenReady = true) },
            {
                says(playWhenReady = true)
                player.setNotice(PlaybackNotice.Trying)
            },
        )
        for ((index, play) in plays.withIndex()) {
            vm.switchToLocalControl()
            core.moves.clear()
            holds("a", "b")
            play()
            hears(device(phone, own, active = true), device("pc", null))
            repeat(2) { vm.transferPlaybackToDevice("pc") }
            settles()
            assertEquals("$index still plays here", emptyList<Any>(), core.moves)
            assertNull(open)

            says()
            player.setNotice(null)
            waitFor { core.moves.isNotEmpty() }
            settles()
            val (target, sent, id) = core.moves.single()
            assertEquals("pc" to listOf("a", "b"), target to sent.queueSongIds)
            assertTrue("$index goes there as it was", sent.isPlaying)
            assertEquals(45_000uL, sent.positionMs)
            assertNull("nobody has answered", controlled)
            assertEquals("Studio", open?.to?.name)

            hears(device(phone, own), device("pc", sent.answers(id), active = true))
            waitFor { controlled == "pc" }
            assertNull(open)
            assertFalse(player.playbackState.value.playWhenReady)
        }
    }

    private fun followPlayingDevice() {
        vm.phoneQueueChecked = true
        vm.updateUiStateForTest { it.copy(config = it.config.copy(followPlayingDevice = true)) }
    }

    @Test
    fun followingAnotherPlayerWaitsForTheListenersMove() = withPhone {
        followPlayingDevice()
        holds("a", "b", playing = true)
        val (_, id) = leaves()
        val tv = device("tv", remoteSnapshot(listOf("c")), active = true)
        hears(device(phone, own), device("pc", null), tv)
        assertNull("waiting for Studio", controlled)
        vm.connectController.moves.unanswered(checkNotNull(id))
        hears(device(phone, own), device("pc", null), tv)
        assertNull("the listener can retry", controlled)
        vm.moveMusicAgain()
        waitFor { core.moves.size == 2 }
        assertEquals(listOf("a", "b"), core.moves.last().second.queueSongIds)
    }

    @Test
    fun followingAnotherPlayerKeepsTheMusicInTheMoveQuestion() = withPhone {
        followPlayingDevice()
        holds("a", "b")
        val pc = device("pc", remoteSnapshot(listOf("x"), playing = false))
        hears(device(phone, own), pc)
        vm.transferPlaybackToDevice("pc")
        assertEquals("pc", vm.moveQuestion.value?.device?.deviceId)
        hears(device(phone, own), pc, device("tv", remoteSnapshot(listOf("c")), active = true))
        assertNull("the listener is choosing", controlled)
        assertEquals("a", vm.uiState.value.effectivePlayback.currentTrackId)
    }

    @Test
    fun returningToAPausedPhoneFollowsTheDeviceThatWasAlreadyPlaying() = withPhone {
        followPlayingDevice()
        holds("a", "b")
        says(isBuffering = true)
        hears(device(phone, own), device("pc", remoteSnapshot(listOf("x")), active = true))
        assertNull(controlled)
        says()
        runCurrent()
        repeat(2) {
            vm.onAppForegrounded()
            runCurrent()
            assertEquals("pc", controlled)
        }
        assertTrue(core.sentCommands.isEmpty() && core.moves.isEmpty() && core.claims == 0)
    }

    @Test
    fun aPausedSongGoesThereAsPaused() = withPhone {
        holds("a", "b")
        val (sent, _) = leaves()
        assertFalse(sent.isPlaying)
        assertEquals(false, open?.playing)
    }

    @Test
    fun musicThatIsStillLookedUpHereIsGivenUpWithTheMove() = withPhone {
        holds("a", "b")
        val before = vm.connectController.supersedeQueueCommand()
        leaves()
        assertEquals("once by the move", before + 2, vm.connectController.supersedeQueueCommand())
    }

    @Test
    fun nothingThereIsNothingAndNeverTheMusicThatIsPausedHere() = withPhone {
        holds("a", "b")
        for (there in listOf(null, remoteSnapshot(emptyList()))) {
            hears(device(phone, own), device("pc", remoteSnapshot(listOf("c")), active = true), device("tv", null))
            vm.selectRemoteDeviceToControl("pc")
            hears(device(phone, own), device("pc", there, active = true), device("tv", null))
            assertEquals("pc", controlled)
            vm.transferPlaybackToDevice("tv")
            settles()
            assertEquals("only the controls go on", "tv", controlled)

            vm.transferPlaybackToDevice(phone)
            settles()
            assertNull("back at once", controlled)
            assertNull(open)
            assertNull(vm.moveQuestion.value)
            assertEquals(0 to emptyList<Any>(), core.claims to core.moves)
            assertFalse(player.playbackState.value.playWhenReady)
            assertEquals("a", vm.uiState.value.effectivePlayback.currentTrackId)
        }
    }

    @Test
    fun theMusicComesHomeAndTheOtherDeviceIsShownUntilThen() = withPhone {
        holds("a", "b")
        fun TestScope.room(movedAway: Boolean) = hears(
            device(phone, own.copy(movedAway = movedAway)),
            device("pc", remoteSnapshot(listOf("c", "d")), active = true),
        )
        room(movedAway = false)
        vm.selectRemoteDeviceToControl("pc")
        vm.transferPlaybackToDevice(phone)
        settles()
        assertEquals("music of its own", phone, vm.moveQuestion.value?.device?.deviceId)
        vm.setShowConnectSheet(false)
        assertNull(vm.moveQuestion.value)
        assertEquals(0, core.claims)

        room(movedAway = true)
        vm.transferPlaybackToDevice(phone)
        settles()
        assertNull("it went away from here", vm.moveQuestion.value)
        assertEquals(1, core.claims)
        assertEquals("pc", controlled)
        assertEquals("c", vm.uiState.value.effectivePlayback.currentTrackId)
        assertEquals(true, open?.isMoving)

        holds("c", "d", playing = true)
        waitFor { controlled == null && open == null }
    }

    @Test
    fun aDeviceThatLeavesIsNotWaitedForAndItsLateAnswerStillCounts() = withPhone {
        holds("a", "b", playing = true)
        val (sent, id) = leaves()
        hears(device(phone, own, active = true))
        assertEquals(false, open?.isMoving)
        assertFalse("nothing starts by itself", player.playbackState.value.playWhenReady)
        vm.moveMusicAgain()
        settles()
        assertEquals("Couldn’t reach Studio. Nothing was changed.", vm.uiState.value.notice?.message)
        assertEquals(1, core.moves.size)

        hears(device(phone, own), device("pc", sent.answers(id), active = true))
        waitFor { controlled == "pc" }
    }

    @Test
    fun theAnswerCountsAlsoWhenTheAppWasClosedMeanwhile() = withPhone {
        holds("a", "b", playing = true)
        val (sent, id) = leaves()
        ViewModelStore().apply { put("screen", vm) }.clear()
        settles()
        assertNull(ControlledPlayer.current.value)

        hears(device(phone, own), device("pc", sent.answers(id), active = true))
        waitFor { ControlledPlayer.current.value?.deviceId == "pc" }
        assertEquals("a" to "Studio", ControlledPlayer.current.value?.playback?.let { it.currentTrackId to it.sourceLabel })
        assertTrue("the phone decides about nothing here", player.playbackState.value.isRemoteControlling)
        val saved = app.getSharedPreferences("controlled_device", Context.MODE_PRIVATE)
        waitFor { saved.getString("id", null) == "pc" }

        vm = open()
        waitFor { controlled == "pc" }
        assertEquals("a", vm.uiState.value.effectivePlayback.currentTrackId)
        assertNull(open)
    }

    /** The app was closed while this phone controlled the studio, and is opened without a server. */
    @Test
    fun signingOutForgetsTheStudioAndItsSongAlsoWhileTheServerIsAway() = withPhone {
        holds("a", "b", playing = true)
        val (sent, id) = leaves()
        ViewModelStore().apply { put("screen", vm) }.clear()
        settles()
        hears(device(phone, own), device("pc", sent.answers(id), active = true))
        waitFor { ControlledPlayer.current.value?.deviceId == "pc" }
        val saved = app.getSharedPreferences("controlled_device", Context.MODE_PRIVATE)
        waitFor { saved.getString("id", null) == "pc" }
        checkNotNull(core.capturedEventListener)
            .onConnectStateChanged(FfiConnectState(false, emptyList(), null, emptyMap()))

        vm = open()
        settles()
        assertEquals("the phone waits for the studio", "pc", ControlledPlayer.current.value?.deviceId)
        vm.disconnectSession()
        waitFor { vm.disconnectSessionJob?.isCompleted == true }
        waitFor { ControlledPlayer.current.value == null }
        assertEquals(emptyMap<String, Any>(), saved.all)
    }

    /** The studio sends its song here, and the connection breaks while it still loads. */
    @Test
    fun aSongThatWasSentPlaysAfterABreakOnlyWhileItIsStillWaitedFor() = runTest(dispatcher) {
        for ((away, plays) in listOf(3_000L to 1, 11_000L to 0)) {
            val scope = CoroutineScope(SupervisorJob() + dispatcher)
            val here = SoulbeetMediaRepository()
            val bridge = ConnectRemoteControlTest.FakeConnectPlaybackBridge()
            val room = ConnectRemoteControlTest.StubCoreClient(listOf("a").associateWith { sampleTrack(it, it, "Artist") })
            val controller = SoulbeetConnectController(
                appContext = null,
                appScope = scope,
                playbackBridge = bridge,
                mediaRepository = here,
                ioDispatcher = dispatcher,
                mainDispatcher = dispatcher,
                coreAwaitProvider = { room },
                coreGetProvider = { room },
                configProvider = { PersistedAppConfig(deviceId = "phone") },
            )
            fun loads(starts: Boolean) {
                here.updateActiveTrack("a", "a", "", "", null, 200_000, listOf("a"), 0, false, false, 0, false, null)
                here.updatePlaybackStatus(false, isBuffering = starts, 0, 200_000, playWhenReady = starts)
                runCurrent()
            }
            try {
                controller.attachCore(room)
                val listener = requireNotNull(room.capturedEventListener)
                val sent = remoteSnapshot(listOf("a"), playing = true)
                listener.onConnectEvent(FfiConnectEvent.Command("pc", FfiConnectCommand.TransferPlayback("pc", sent, "m1")))
                runCurrent()
                assertEquals(1, bridge.playQueueCalls.size)
                loads(starts = true)

                listener.onConnectStateChanged(FfiConnectState(false, emptyList(), null, emptyMap()))
                runCurrent()
                assertEquals("paused when the connection is lost", 1, bridge.pauseCount)
                loads(starts = false)
                ShadowSystemClock.advanceBy(Duration.ofMillis(away))

                val waits = sent.copy(isPlaying = false, receipt = FfiMoveReceipt("m1", settled = false))
                listener.onConnectStateChanged(
                    FfiConnectState(true, listOf(device("phone", waits, active = true), device("pc", null)), "phone", emptyMap()),
                )
                runCurrent()
                assertEquals("back after $away ms", plays, bridge.playCount)
            } finally {
                controller.detachAndDisconnect(room)
                scope.cancel()
            }
        }
    }

    @Test
    fun theQuestionStaysWhenItsDeviceLeavesOrTheMusicStartsByItself() = withPhone {
        holds("a", "b")
        hears(device(phone, own, active = true), device("pc", remoteSnapshot(listOf("c"), playing = false)))
        vm.transferPlaybackToDevice("pc")
        settles()
        hears(device(phone, own, active = true))
        assertEquals("Studio", vm.moveQuestion.value?.device?.name)
        holds("a", "b", playing = true)
        settles()
        assertEquals("Studio", vm.moveQuestion.value?.device?.name)
        vm.closeMoveQuestion()
        assertNull(vm.moveQuestion.value)
    }

    @Test
    fun theQuestionClosesWhenTheListenerChoosesOtherMusic() = withPhone {
        holds("a", "b", playing = true)
        val studio = device("pc", remoteSnapshot(listOf("c"), playing = false))
        hears(device(phone, own, active = true), studio, device("tv", remoteSnapshot(listOf("e")), active = false))
        val chosen = listOf({ vm.playQueueIndex(1) }, { vm.selectRemoteDeviceToControl("tv") }, { vm.playQueueIndex(0) })
        for ((index, choose) in chosen.withIndex()) {
            vm.transferPlaybackToDevice("pc")
            settles()
            assertEquals("$index", "Studio", vm.moveQuestion.value?.device?.name)
            choose()
            settles()
            assertNull("$index", vm.moveQuestion.value)
        }
        assertEquals(emptyList<Any>(), core.moves)
    }

    @Test
    fun aDroppedSongThatWaitsForUndoStaysHereAndItsUndoStillWorks() = withPhone {
        holds("a", "b", "c", playing = true)
        settles()
        vm.dropDiscoveryTrackWithUndo("b", "b")
        assertEquals(listOf("b"), cuts.copies)
        holds("a", "c", playing = true)
        val (sent, id) = leaves()
        assertEquals(listOf("a", "c"), sent.queueSongIds)
        hears(device(phone, own), device("pc", sent.answers(id), active = true))
        waitFor { controlled == "pc" }
        val key = cuts.openCuts.value.single()
        vm.undo(checkNotNull(vm.uiState.value.undoNotice).key)
        settles()
        assertEquals("back in the queue that stayed here", listOf(key), cuts.restored)
        assertEquals(emptyList<Any>(), core.sentCommands)
    }
}
