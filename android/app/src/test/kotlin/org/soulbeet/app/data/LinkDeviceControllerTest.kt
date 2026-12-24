package org.soulbeet.app.data

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private const val HOME = "http://nas:9765"

@OptIn(ExperimentalCoroutinesApi::class)
class LinkDeviceControllerTest {
    private class Server(private val held: CompletableDeferred<Unit>? = null) : PairingServer {
        val revoked = mutableListOf<String>()
        var made = 0
        var refusal: PairingFailure? = null
        var status: PairingAnswer<PairingStatus> = PairingAnswer.Told(PairingStatus(PairingState.PENDING))

        override suspend fun create(): PairingAnswer<PairingCode> {
            made += 1
            val id = "pair-$made"
            held?.await()
            return refusal?.let { PairingAnswer.Refused(it) }
                ?: PairingAnswer.Told(PairingCode(id, "https://music.example.com", "", "0000-0000", 90, false))
        }

        override suspend fun status(id: String) = status

        override suspend fun revoke(id: String): PairingAnswer<Unit> {
            revoked += id
            status = PairingAnswer.Told(PairingStatus(PairingState.REVOKED))
            return PairingAnswer.Told(Unit)
        }
    }

    private fun TestScope.open(
        server: Server,
        clock: () -> ClockReading = { ClockReading(currentTime, currentTime) },
    ): LinkDeviceController {
        val controller = LinkDeviceController(this, clock)
        controller.open(server, "alice", HOME, isOpenHttp = false)
        runCurrent()
        return controller
    }

    private val LinkDeviceController.phase get() = state.value?.view?.phase

    private fun TestScope.pass(ms: Long) {
        advanceTimeBy(ms)
        runCurrent()
    }

    @Test
    fun aCodeIsShownFollowedAndRevokedOnClosing() = runTest {
        val server = Server()
        val controller = open(server)
        assertEquals(LinkPhase.Live, controller.phase)
        assertEquals("https://music.example.com", controller.state.value?.address)
        pass(5_000)
        assertNotNull(controller.state.value?.view?.code)
        controller.close()
        runCurrent()
        assertNull(controller.state.value)
        assertEquals(listOf("pair-1"), server.revoked)
    }

    @Test
    fun aCodeThatArrivesAfterClosingIsRevokedAndNotShown() = runTest {
        val held = CompletableDeferred<Unit>()
        val server = Server(held)
        val controller = open(server)
        assertEquals(LinkPhase.Creating, controller.phase)
        assertEquals(HOME, controller.state.value?.address)
        controller.close()
        held.complete(Unit)
        runCurrent()
        assertNull(controller.state.value)
        assertEquals(listOf("pair-1"), server.revoked)
    }

    @Test
    fun anExpiredCodeIsRevokedAndANewOneTakesItsPlace() = runTest {
        val server = Server()
        val controller = open(server)
        pass(89_000)
        assertEquals(LinkPhase.Expired, controller.phase)
        assertEquals(listOf("pair-1"), server.revoked)
        controller.again()
        runCurrent()
        assertEquals(LinkPhase.Live, controller.phase)
        assertEquals("pair-2", controller.state.value?.view?.code?.id)
        assertEquals(setOf("pair-1"), server.revoked.toSet())
        controller.close()
    }

    @Test
    fun aDoubleTapMakesOneCode() = runTest {
        val server = Server()
        val controller = open(server)
        controller.again()
        pass(200)
        controller.again()
        pass(200)
        controller.again()
        assertEquals(2, server.made)
        pass(500)
        controller.again()
        runCurrent()
        assertEquals(3, server.made)
        controller.close()
    }

    @Test
    fun aCodeThatArrivesTooLateIsNotShownForAMoment() = runTest {
        val held = CompletableDeferred<Unit>()
        val server = Server(held)
        val controller = open(server)
        pass(95_000)
        held.complete(Unit)
        runCurrent()
        assertEquals(LinkPhase.Expired, controller.phase)
        assertEquals(listOf("pair-1"), server.revoked)
        controller.close()
    }

    @Test
    fun aLinkedDeviceIsNamedAndNothingIsRevoked() = runTest {
        val server = Server()
        val controller = open(server)
        server.status = PairingAnswer.Told(PairingStatus(PairingState.REDEEMED, "Living room TV"))
        pass(2_250)
        assertEquals(LinkPhase.Linked("Living room TV"), controller.phase)
        controller.close()
        runCurrent()
        assertNull(controller.state.value)
        assertTrue(server.revoked.isEmpty())
    }

    @Test
    fun theWaitForTheNextCodeEndsOnAClockThatMovesWhileTheSheetWorks() = runTest {
        var at = 0L
        var read = 0
        val clock = {
            if (currentTime != at) {
                at = currentTime
                read = 0
            }
            // The first moment is one millisecond late, so the last one has one left.
            val now = if (at == 0L) 1 else at + read++
            ClockReading(now, now)
        }
        val controller = open(Server().apply { refusal = PairingFailure.TooMany(42) }, clock)
        pass(45_000)
        assertEquals(0L, controller.state.value?.view?.leftSecs)
        controller.close()
    }

    @Test
    fun aRefusedCodeNamesWhyAndCountsDown() = runTest {
        val server = Server().apply { refusal = PairingFailure.TooMany(42) }
        val controller = open(server)
        pass(2_000)
        assertEquals(LinkPhase.Failed(PairingFailure.TooMany(42)), controller.phase)
        assertEquals(40L, controller.state.value?.view?.leftSecs)
        pass(40_250)
        assertEquals(0L, controller.state.value?.view?.leftSecs)
        controller.close()
    }
}
