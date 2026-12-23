package org.soulbeet.app

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiActiveDiscoveryPlay
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiMoveArrivals
import org.soulbeet.core.FfiMoveReceipt
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.newMove
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice

/** As in `lib/shared/src/device_move.rs`. */
internal const val MOVE_ANSWER_MS = 10_000L
internal const val MOVE_SHOWN_MS = 500L

/** The listener moves the music from this phone, on to another device, and back. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class DeviceMovesTest {
    private fun music(song: String?, playing: Boolean = true, queue: List<String> = listOfNotNull(song)) =
        buildPlaybackSnapshotFromState(
            MediaPlaybackUiState(
                currentTrackId = song, queueTrackIds = queue, currentIndex = queue.lastIndexOf(song).coerceAtLeast(0),
                isPlaying = playing, title = song.orEmpty(), artist = "Artist", durationMs = 252_000L,
            ),
            104_000L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF,
        )

    private fun device(id: String, active: Boolean = false, plays: FfiPlaybackSnapshot? = null) =
        FfiConnectDevice(id, id.replaceFirstChar(Char::uppercase), FfiDevicePlatform.DESKTOP, active, 1L, plays)

    private fun room(vararg devices: FfiConnectDevice, connected: Boolean = true) = FfiConnectState(
        connected = connected,
        devices = devices.toList(),
        activeDeviceId = devices.firstOrNull { it.isActive }?.deviceId,
        snapshots = devices.mapNotNull { d -> d.snapshot?.let { d.deviceId to it } }.toMap(),
    )

    private fun FfiPlaybackSnapshot.answers(id: String?, settled: Boolean = true) =
        copy(receipt = FfiMoveReceipt(checkNotNull(id), settled))

    private inner class Phone(scope: TestScope) : MovingPhone {
        val core = ConnectRemoteControlTest.StubCoreClient(emptyMap())
        var coreIsThere = true
        var here = music("s1", queue = listOf("s1", "s2", "s1"))
        var pauses = true
        var choices = 0
        var played = 0
        val playedThere = mutableListOf<String>()
        val notReached = mutableListOf<String>()
        val taken = mutableListOf<Pair<String, FfiPlaybackSnapshot>>()
        var dismissed: String? = null
        var frozen = false
        val confirmed = mutableListOf<MoveEnd>()
        /** Time that passed while the phone slept, which no timer has counted. */
        var slept = 0L
        val moves = DeviceMoves(scope.backgroundScope) { scope.testScheduler.currentTime + slept }
        val mover = MusicMover(
            scope.backgroundScope, { UnconfinedTestDispatcher(scope.testScheduler) },
            { core.takeIf { coreIsThere } }, moves, this, { 1_700_000_000_000L + scope.testScheduler.currentTime },
        )

        init {
            scope.backgroundScope.launch(UnconfinedTestDispatcher(scope.testScheduler)) {
                moves.arrived.mapNotNull { it?.to }.collect {
                    confirmed += it
                    control(it.deviceId)
                    moves.forget()
                }
            }
        }

        override val deviceId = "phone"
        override var controlledId: String? = null
        override val controlledName get() = controlledId?.replaceFirstChar(Char::uppercase)
        override var connectState: FfiConnectState? = room(device("phone", active = true), device("kitchen"))
        override var isOffline = false
        override val isPlayingHere get() = here.isPlaying
        override fun nameOf(device: FfiConnectDevice) =
            DeviceNames(emptyList(), connectState?.devices.orEmpty(), deviceId).of(device.deviceId, device.name)
        override fun musicNow() =
            controlledId?.let { connectState?.snapshots?.get(it) ?: music(null, playing = false) } ?: here
        override fun ownMusic() = here
        override suspend fun pauseHere(): Boolean {
            if (pauses) here = here.copy(isPlaying = false)
            return pauses
        }
        override suspend fun handOver(send: suspend (FfiPlaybackSnapshot) -> Unit) {
            frozen = true
            send(here)
            frozen = false
        }
        override fun musicChosen() {
            choices++
            moves.forget()
        }
        override fun playHere() { played++ }
        override fun playThere(device: MoveEnd) { playedThere += device.deviceId }
        override fun control(deviceId: String) { controlledId = deviceId }
        override fun letGo() { controlledId = null }
        override fun keepOut(deviceId: String?) { dismissed = deviceId }
        override fun takeMusic(fromDeviceId: String, music: FfiPlaybackSnapshot) { taken += fromDeviceId to music }
        override fun saysNotReached(deviceName: String) { notReached += deviceName }

        fun list(state: FfiConnectState) {
            connectState = state
            moves.listed(state)
        }
    }

    private fun onPhone(test: suspend TestScope.(Phone) -> Unit) = runTest { test(Phone(this)) }

    private fun TestScope.pass(ms: Long) {
        advanceTimeBy(ms)
        runCurrent()
    }

    @Test
    fun thePhonePausesFirstAndTakesTheControlsOnlyAfterTheOtherDeviceAnswered() = onPhone { phone ->
        phone.mover.moveTo("kitchen")
        phone.mover.moveTo("kitchen")
        runCurrent()
        assertFalse(phone.here.isPlaying)
        val (target, sent, id) = phone.core.moves.single()
        assertEquals("kitchen", target)
        assertTrue("it goes there as it was", sent.isPlaying)
        assertEquals(listOf("s1", "s2", "s1"), sent.queueSongIds)
        assertEquals(2u, sent.queueIndex)
        assertEquals(104_000uL, sent.positionMs)
        assertNull(sent.receipt)
        assertTrue(checkNotNull(id).length <= 64)

        // The server believes it at once, and an older one says so without a receipt.
        for (believed in listOf(sent.answers(id, settled = false), sent)) {
            phone.list(room(device("phone"), device("kitchen", active = true, plays = believed)))
            pass(MOVE_SHOWN_MS + 100)
            assertTrue(checkNotNull(phone.moves.open.value).isMoving)
        }
        assertNull(phone.controlledId)

        phone.moves.heard("kitchen", sent.answers(id))
        runCurrent()
        assertEquals("kitchen", phone.controlledId)
        assertEquals("Kitchen", phone.confirmed.single().name)
        assertNull(phone.moves.open.value)
        assertEquals(0, phone.played)
    }

    private fun Phone.asksAbout() = moves.question.value?.let { it.device.deviceId to it.held.givesWay() }

    @Test
    fun musicThatIsThereAlreadyGivesWayOnlyToAListenerWhoSawIt() = onPhone { phone ->
        fun holds(song: String) =
            room(device("phone", active = true), device("kitchen", plays = music(song, playing = false)))
        phone.connectState = holds("s8")
        phone.mover.moveTo("kitchen")
        assertEquals("kitchen" to "s8", phone.asksAbout())
        phone.connectState = holds("s9")
        phone.mover.moveTo("kitchen", replaces = "s8")
        runCurrent()
        assertEquals("it has other music by now", "kitchen" to "s9", phone.asksAbout())
        assertTrue(phone.here.isPlaying)
        assertTrue(phone.core.moves.isEmpty())

        phone.mover.moveTo("kitchen", replaces = "s9")
        runCurrent()
        assertNull(phone.asksAbout())
        assertEquals("kitchen", phone.core.moves.single().first)
    }

    @Test
    fun theSameSongOrNothingThereNeedsNoQuestion() = onPhone { phone ->
        for (there in listOf(music("s1", playing = false), music(null, playing = false), null)) {
            phone.connectState = room(device("phone", active = true), device("kitchen", plays = there))
            phone.mover.moveTo("kitchen")
            runCurrent()
            assertNull(phone.asksAbout())
            phone.moves.forget()
        }
        assertEquals(3, phone.core.moves.size)
    }

    @Test
    fun comingHomeDoesNotReplaceTheMusicThatIsHereWithoutAQuestion() = onPhone { phone ->
        phone.here = phone.here.copy(isPlaying = false)
        phone.controlledId = "kitchen"
        phone.connectState = room(device("phone"), device("kitchen", active = true, plays = music("s5")))
        phone.mover.bringHere()
        runCurrent()
        assertEquals("phone" to "s1", phone.asksAbout())
        assertEquals(0, phone.core.claims)
        phone.mover.moveTo("phone", replaces = "s1")
        runCurrent()
        assertEquals(1, phone.core.claims)
        phone.moves.unanswered(checkNotNull(phone.moves.open.value).id)
        phone.mover.moveAgain()
        runCurrent()
        assertEquals("agreed already", 2, phone.core.claims)
    }

    @Test
    fun aDeviceWithoutMusicOnlyGivesTheControlsBack() = onPhone { phone ->
        phone.controlledId = "kitchen"
        phone.connectState = room(device("phone"), device("kitchen", active = true, plays = music(null, playing = false)))
        phone.mover.bringHere()
        runCurrent()
        assertNull(phone.controlledId)
        assertEquals(0, phone.core.claims)
        assertNull(phone.moves.open.value)
    }

    @Test
    fun musicThatWaitsForOneDeviceStillPlaysWhenItGoesToAnother() = onPhone { phone ->
        phone.connectState = room(device("phone", active = true), device("living"), device("kitchen"))
        phone.mover.moveTo("living")
        runCurrent()
        phone.moves.unanswered(checkNotNull(phone.moves.open.value).id)
        phone.mover.moveTo("kitchen")
        runCurrent()
        assertTrue(phone.core.moves.last().second.isPlaying)
    }

    @Test
    fun aMoveIsAChoiceOfMusicAndStaysOpenAfterIt() = onPhone { phone ->
        phone.mover.moveTo("kitchen")
        runCurrent()
        assertEquals(1, phone.choices)
        phone.moves.unanswered(checkNotNull(phone.moves.open.value).id)
        phone.mover.moveAgain()
        runCurrent()
        assertEquals(2, phone.choices)
        assertTrue(checkNotNull(phone.moves.open.value).isMoving)
        phone.moves.forget()
        phone.connectState = room(device("phone"), device("kitchen", active = true, plays = music("s5")))
        phone.mover.bringHere("s1")
        runCurrent()
        assertEquals(3, phone.choices)
        assertTrue(checkNotNull(phone.moves.open.value).isMoving)
    }

    @Test
    fun anOlderDeviceAnswersWithTheSongItPlays() = onPhone { phone ->
        phone.mover.moveTo("kitchen")
        pass(MOVE_SHOWN_MS)
        phone.moves.heard("kitchen", music("s1", playing = false))
        phone.moves.heard("kitchen", music("s9"))
        phone.moves.heard("study", music("s1"))
        runCurrent()
        assertNull(phone.controlledId)
        phone.moves.heard("kitchen", music("s1"))
        runCurrent()
        assertEquals("kitchen", phone.controlledId)
    }

    @Test
    fun aPausedSongStaysPaused() = onPhone { phone ->
        phone.here = phone.here.copy(isPlaying = false)
        phone.mover.moveTo("kitchen")
        pass(MOVE_SHOWN_MS)
        assertFalse(phone.core.moves.single().second.isPlaying)
        phone.moves.heard("kitchen", music("s1", playing = false))
        runCurrent()
        assertEquals("kitchen", phone.controlledId)
    }

    @Test
    fun withoutAnAnswerTheListenerDecidesAndNothingStartsByItself() = onPhone { phone ->
        phone.mover.moveTo("kitchen")
        pass(MOVE_ANSWER_MS - 100)
        assertTrue(checkNotNull(phone.moves.open.value).isMoving)
        pass(200)
        val waits = checkNotNull(phone.moves.open.value)
        assertFalse(waits.isMoving)
        assertEquals(104_000uL, waits.positionMs)
        assertEquals("s1", waits.title)
        pass(60_000)
        assertEquals(waits, phone.moves.open.value)
        assertEquals(1, phone.core.moves.size)
        assertEquals(0, phone.played)

        phone.mover.moveAgain()
        phone.mover.moveAgain()
        runCurrent()
        val (first, second) = phone.core.moves
        assertNotEquals(first.third, second.third)
        assertTrue("as it was when it left", second.second.isPlaying)

        phone.mover.stay()
        assertEquals(1, phone.played)
        phone.moves.heard("kitchen", music("s1").answers(second.third))
        pass(1_000)
        assertNull("too late", phone.controlledId)
    }

    @Test
    fun aLateAnswerConfirmsAlsoTheAttemptBeforeAndAlsoInAList() = onPhone { phone ->
        phone.mover.moveTo("kitchen")
        pass(MOVE_ANSWER_MS + 100)
        val first = phone.core.moves.single().third
        phone.mover.moveAgain()
        pass(MOVE_ANSWER_MS + 100)
        phone.list(room(connected = false))
        phone.list(room(connected = true))
        assertFalse(checkNotNull(phone.moves.open.value).isMoving)
        phone.list(room(device("phone"), device("kitchen", active = true, plays = music("s1").answers(first))))
        runCurrent()
        assertEquals("kitchen", phone.controlledId)
    }

    @Test
    fun aDeviceThatLeavesOrACutWireEndsTheWaitingAtOnce() = onPhone { phone ->
        phone.mover.moveTo("kitchen")
        runCurrent()
        phone.list(room(device("phone", active = true)))
        assertFalse(checkNotNull(phone.moves.open.value).isMoving)
        phone.mover.moveAgain()
        assertEquals(listOf("Kitchen"), phone.notReached)

        phone.moves.forget()
        phone.connectState = room(device("phone", active = true), device("kitchen"))
        phone.coreIsThere = false
        phone.mover.moveTo("kitchen")
        runCurrent()
        assertFalse(checkNotNull(phone.moves.open.value).isMoving)
    }

    @Test
    fun whatCannotBeReachedIsSaidBeforeAnythingPauses() = onPhone { phone ->
        val before = phone.connectState
        for (state in listOf(room(device("phone")), room(device("phone"), device("kitchen"), connected = false), null)) {
            phone.connectState = state
            phone.mover.moveTo("kitchen")
        }
        phone.connectState = before
        phone.isOffline = true
        phone.mover.moveTo("kitchen")
        runCurrent()
        assertEquals(4, phone.notReached.size)
        assertTrue(phone.here.isPlaying)
        assertNull(phone.moves.open.value)
        assertTrue(phone.core.moves.isEmpty())

        phone.isOffline = false
        phone.pauses = false
        phone.mover.moveTo("kitchen")
        runCurrent()
        assertTrue("two devices would play", phone.core.moves.isEmpty())
        assertEquals(5, phone.notReached.size)
        phone.pauses = true
        phone.mover.moveTo("kitchen")
        runCurrent()
        assertEquals(1, phone.core.moves.size)
    }

    @Test
    fun aPhoneWithoutMusicOnlyTakesTheControls() = onPhone { phone ->
        phone.here = music(null, playing = false)
        phone.mover.moveTo("kitchen")
        assertEquals("kitchen", phone.controlledId)
        assertTrue(phone.core.moves.isEmpty())
    }

    @Test
    fun theMusicOfTheControlledDeviceMovesOnToAThirdOne() = onPhone { phone ->
        phone.here = phone.here.copy(isPlaying = false)
        phone.connectState =
            room(device("phone"), device("living", active = true, plays = music("s5")), device("kitchen"))
        phone.controlledId = "living"
        phone.mover.moveTo("kitchen")
        runCurrent()
        val (_, sent, id) = phone.core.moves.single()
        assertEquals("s5", sent.songId)
        assertEquals("living", phone.controlledId)
        assertEquals(MoveEnd("living", "Living"), phone.moves.open.value?.from)
        phone.moves.unanswered(checkNotNull(id))
        phone.mover.stay()
        assertEquals("it plays on where it was", listOf("living"), phone.playedThere)
        assertEquals(0, phone.played)
    }

    @Test
    fun comingHomeAsksOnceAndNeverStopsAThirdDevice() = onPhone { phone ->
        phone.here = phone.here.copy(isPlaying = false)
        phone.connectState = room(device("phone"), device("kitchen", active = true, plays = music("s5")))
        phone.controlledId = "kitchen"
        phone.mover.bringHere("s1")
        phone.mover.bringHere("s1")
        runCurrent()
        assertEquals(1, phone.core.claims)
        assertEquals("until its music is here", "kitchen", phone.controlledId)
        assertNull(phone.moves.open.value?.to)
        pass(MOVE_ANSWER_MS + 100)
        assertFalse(checkNotNull(phone.moves.open.value).isMoving)
        phone.moves.forget()

        phone.connectState = room(
            device("phone"), device("kitchen", plays = music("s5")), device("living", active = true, plays = music("s7")),
        )
        phone.mover.bringHere("s1")
        runCurrent()
        assertEquals(1, phone.core.claims)
        assertEquals("kitchen" to "s5", phone.taken.single().let { (from, music) -> from to music.songId })
        assertEquals("living", phone.dismissed)
    }

    @Test
    fun musicThatWasMovedAwayGivesWayWithoutAQuestion() = onPhone { phone ->
        phone.here = phone.here.copy(isPlaying = false)
        phone.controlledId = "kitchen"
        fun room(moved: Boolean, left: FfiPlaybackSnapshot = phone.here) = room(
            device("phone", plays = left.copy(movedAway = moved)), device("kitchen", active = true, plays = music("s5")),
            device("living", plays = music("s7", playing = false).copy(movedAway = moved)),
        )
        for (target in listOf("phone", "living")) {
            phone.connectState = room(moved = false)
            phone.mover.moveTo(target)
            runCurrent()
            assertEquals(target, phone.asksAbout()?.first)
            phone.moves.forget()
            phone.connectState = room(moved = true)
            phone.mover.moveTo(target)
            runCurrent()
            assertNull(phone.asksAbout())
            assertTrue(checkNotNull(phone.moves.open.value).isMoving)
            phone.moves.forget()
        }
        // The server has not heard of the other song yet.
        phone.connectState = room(moved = true, left = music("s2", playing = false))
        phone.mover.bringHere()
        assertEquals("phone", phone.asksAbout()?.first)
    }

    @Test
    fun aQueueThatDoesNotTravelAsAWholeIsNotLostForTheSameSong() = onPhone { phone ->
        val queue = List(500) { "s$it" }
        phone.here = music("s1", playing = false, queue = queue)
        phone.connectState = room(device("phone"), device("kitchen", active = true, plays = music("s1")))
        phone.controlledId = "kitchen"
        phone.mover.bringHere()
        assertEquals("phone" to "s1", phone.asksAbout())
        phone.moves.forget()
        phone.here = music("s1", playing = false, queue = queue.dropLast(1))
        phone.mover.bringHere()
        runCurrent()
        assertNull(phone.asksAbout())
        assertEquals(1, phone.core.claims)
    }

    @Test
    fun aDeviceThatLeftDuringItsQuestionIsStillNamed() = onPhone { phone ->
        val (one, two) = device("k1", plays = music("s8")) to device("k2", plays = music("s9"))
        val here = device("phone", active = true)
        phone.connectState = room(here, one.copy(name = "Chrome"), two.copy(name = "Chrome"))
        phone.mover.moveTo("k2")
        assertEquals(MoveEnd("k2", "Chrome (2)"), phone.moves.question.value?.device)
        phone.connectState = room(here)
        phone.mover.moveTo("k2", replaces = "s9")
        assertEquals(listOf("Chrome (2)"), phone.notReached)
        assertNull(phone.asksAbout())
        assertTrue(phone.here.isPlaying)
    }

    @Test
    fun theTenSecondsAlsoPassWhileThePhoneSleeps() = onPhone { phone ->
        for (wakes in listOf(phone.moves::looksAtTheClock) + { phone.list(checkNotNull(phone.connectState)) }) {
            phone.mover.moveTo("kitchen")
            pass(1_000)
            wakes()
            assertTrue(checkNotNull(phone.moves.open.value).isMoving)
            phone.slept += MOVE_ANSWER_MS
            wakes()
            assertFalse(checkNotNull(phone.moves.open.value).isMoving)
            phone.moves.forget()
        }
    }

    @Test
    fun aMoveFromAnEarlierProcessIsOnlyWaitedForUntilItsTimeIsOver() = onPhone { phone ->
        pass(20_000)
        val now = testScheduler.currentTime
        fun asked(at: Long) = newMove("m1", null, MoveEnd("kitchen", "Kitchen"), phone.here, at.toULong())
        phone.moves.goOn(asked(at = now - 4_000))
        pass(5_999)
        assertTrue(checkNotNull(phone.moves.open.value).isMoving)
        pass(1)
        assertFalse(checkNotNull(phone.moves.open.value).isMoving)
        // The clock of the phone counts from its start.
        phone.moves.goOn(asked(at = now + 100_000))
        assertFalse("restarted since", checkNotNull(phone.moves.open.value).isMoving)
    }

    @Test
    fun aMoveOfSomebodyElseToTheSameDeviceConfirmsThisOneOrEndsItQuietly() = onPhone { phone ->
        for ((song, same) in listOf("s1" to true, "s7" to false)) {
            phone.controlledId = null
            phone.confirmed.clear()
            phone.mover.moveTo("kitchen")
            pass(MOVE_SHOWN_MS)
            val id = phone.core.moves.last().third
            fun says(move: String?, settled: Boolean, plays: String) = phone.list(
                room(device("phone"), device("kitchen", active = true, plays = music(plays).answers(move, settled))),
            )
            says(id, settled = false, plays = "s1")
            says("other", settled = false, plays = song)
            assertTrue(checkNotNull(phone.moves.open.value).isMoving)
            phone.moves.heard("kitchen", music(song).answers("other"))
            runCurrent()
            assertNull("nobody reads that it did not answer", phone.moves.open.value)
            assertEquals(if (same) listOf("kitchen") else emptyList(), phone.confirmed.map { it.deviceId })
        }
    }

    @Test
    fun musicThatPlayedStillPlaysWhenTheListenerAsksForItOnceMore() = onPhone { phone ->
        phone.here = music(null, playing = false)
        phone.controlledId = "kitchen"
        phone.connectState = room(device("phone"), device("kitchen", active = true, plays = music("s5")))
        phone.mover.bringHere()
        runCurrent()
        assertEquals(1, phone.core.claims)
        // The server has paused it, and then the connection was cut.
        phone.connectState = room(device("phone", active = true), device("kitchen", plays = music("s5", playing = false)))
        phone.moves.unanswered(checkNotNull(phone.moves.open.value).id)
        phone.mover.moveAgain()
        assertTrue(phone.taken.single().second.isPlaying)
    }

    @Test
    fun aSongPlaysAlsoWhileItLoadsOrIsTriedAgain() {
        val asked = MediaPlaybackUiState(currentTrackId = "s1", playWhenReady = true)
        for (state in listOf(
            asked.copy(isPlaying = true), asked.copy(isBuffering = true), asked.copy(isSeekPending = true),
            asked.copy(notice = PlaybackNotice.Trying), asked.copy(notice = PlaybackNotice.Retrying),
        )) {
            assertTrue("$state", state.playsSong)
            if (!state.isPlaying) assertFalse("$state", state.copy(playWhenReady = false).playsSong)
        }
        assertFalse(asked.copy(notice = PlaybackNotice.Failed(PlaybackFailure.LOAD)).playsSong)
        assertFalse("its queue is over", asked.copy(endlessEnabled = true, endlessLoading = true).playsSong)
    }

    @Test
    fun whatWasHeardGoesWithTheMusicAndIsNotCountedTwice() = onPhone { phone ->
        val play = FfiActiveDiscoveryPlay("play", "s1", "row", 100L, "https://music.test", "user", 2L, true, 20_000uL, false)
        phone.here = phone.here.copy(activePlay = play)
        phone.core.onMove = { assertTrue("the count rests while it is sent", phone.frozen) }
        phone.mover.moveTo("kitchen")
        runCurrent()
        assertEquals(play, phone.core.moves.single().second.activePlay)
        assertFalse(phone.frozen)
    }

    @Test
    fun thisPhoneAnswersWhenTheSongCanBeHeardOrIsHeld() {
        val arrivals = FfiMoveArrivals()
        assertNull(arrivals.answer("s1", playing = true, held = false))
        assertTrue(arrivals.take("m1", music("s1"), nowMs = 0uL))
        assertFalse("the same move once more", arrivals.take("m1", music("s1"), nowMs = 0uL))
        assertNull("the song from before", arrivals.answer("s9", playing = true, held = false))
        assertEquals(FfiMoveReceipt("m1", false), arrivals.answer("s1", playing = false, held = false))
        assertEquals(FfiMoveReceipt("m1", false), arrivals.answer("s1", playing = false, held = true))
        assertEquals(FfiMoveReceipt("m1", true), arrivals.answer("s1", playing = true, held = false))
        assertEquals(FfiMoveReceipt("m1", true), arrivals.answer("s2", playing = true, held = false))

        assertTrue(arrivals.take("m2", music("s1", playing = false), nowMs = 0uL))
        assertEquals(FfiMoveReceipt("m2", false), arrivals.answer("s1", playing = false, held = false))
        assertEquals(FfiMoveReceipt("m2", true), arrivals.answer("s1", playing = false, held = true))

        assertTrue("an older app names no move", arrivals.take(null, music("s1"), nowMs = 0uL))
        assertTrue(arrivals.take(null, music("s1"), nowMs = 0uL))
        assertNull(arrivals.answer("s1", playing = true, held = false))
    }
}
