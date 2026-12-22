package org.soulbeet.app.data

import kotlinx.coroutines.CompletableDeferred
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

    private fun TestScope.open(server: Server): LinkDeviceController {
        val controller = LinkDeviceController(this) { ClockReading(currentTime, currentTime) }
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
    fun anExpiredCodeIsRevokedAndATapOnItsWayDoesNothing() = runTest {
        val server = Server()
        val controller = open(server)
        pass(89_000)
        assertEquals(LinkPhase.Expired, controller.phase)
        assertEquals(listOf("pair-1"), server.revoked)
        controller.again()
        pass(500)
        assertEquals(LinkPhase.Expired, controller.phase)
        assertEquals(1, server.made)
        pass(100)
        controller.again()
        runCurrent()
        assertEquals(LinkPhase.Live, controller.phase)
        assertEquals("pair-2", controller.state.value?.view?.code?.id)
        assertEquals(setOf("pair-1"), server.revoked.toSet())
        controller.close()
    }

    @Test
    fun aLinkedDeviceIsNamedAndNothingIsRevoked() = runTest {
        val server = Server()
        val controller = open(server)
        server.status = PairingAnswer.Told(PairingStatus(PairingState.REDEEMED, "Living room TV"))
        pass(2_250)
        assertEquals(LinkPhase.Linked("Living room TV"), controller.phase)
        controller.done()
        assertNotNull(controller.state.value)
        pass(600)
        controller.done()
        runCurrent()
        assertNull(controller.state.value)
        assertTrue(server.revoked.isEmpty())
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
