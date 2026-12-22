package org.soulbeet.app.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private const val HOUR = 3_600_000L

class LinkDeviceSessionTest {
    /** Both clocks after [ms], with a wall clock that is [off]. */
    private fun at(ms: Long, off: Long = 0) = ClockReading(1_800_000_000_000 + ms + off, 500 + ms)

    private fun code() = PairingCode("pair-1", "https://music.example.com", "", "0000-0000", 90, false)

    private fun live() = LinkDeviceSession.created(code(), sent = at(0), now = at(100))

    private fun says(state: PairingState, secs: Long? = null) =
        PairingAnswer.Told(PairingStatus(state, "Pixel 8".takeIf { state == PairingState.REDEEMED }, secs))

    private fun refuses(failure: PairingFailure) = PairingAnswer.Refused(failure)

    /** Lets time pass as the sheet does, with a server that is never heard. Returns the last question. */
    private fun LinkDeviceSession.pass(from: Long, to: Long): ClockReading? =
        (from..to step 250).map(::at).lastOrNull { tick(it) }

    private fun assertHidden(session: LinkDeviceSession, now: ClockReading, phase: LinkPhase) {
        val view = session.view(now)
        assertEquals(phase, view.phase)
        assertNull(view.code)
    }

    @Test
    fun aCodeEndsBeforeItDoesOnTheServer() {
        val session = live()
        assertEquals(89, session.view(at(100)).leftSecs)
        session.pass(250, 88_750)
        assertEquals(1, session.view(at(88_750)).leftSecs)
        assertNotNull(session.view(at(88_750)).code)
        assertTrue("asks for the last word at once", session.tick(at(89_000)))
        assertHidden(session, at(89_000), LinkPhase.Expired)
    }

    @Test
    fun aDeviceLinkedInTheLastSecondStillCounts() {
        val session = live()
        val sent = session.pass(250, 89_000)!!
        assertFalse(session.answered(sent, at(89_200), says(PairingState.REDEEMED)))
        assertHidden(session, at(89_200), LinkPhase.Linked("Pixel 8"))
        assertFalse(session.runs(at(89_200)))
    }

    @Test
    fun aCodeNobodySeesAnyLongerIsRevoked() {
        val session = live()
        val sent = session.pass(250, 89_000)!!
        assertTrue(session.answered(sent, at(89_200), says(PairingState.PENDING, 1)))
        assertTrue("looks once more after revoking", session.tick(at(91_250)))
        assertFalse(session.answered(at(91_250), at(91_300), says(PairingState.REVOKED)))
        assertHidden(session, at(91_300), LinkPhase.Expired)
        assertFalse(session.runs(at(91_300)))
    }

    @Test
    fun timeThatThePhoneSleptCountsWithoutAnyAnswer() {
        val session = live()
        session.tick(at(1_000))
        session.tick(at(600_000))
        assertHidden(session, at(600_000), LinkPhase.Expired)
    }

    @Test
    fun aClockThatWasSetNeitherEndsACodeNorMakesItLastLonger() {
        for (off in listOf(-HOUR, HOUR)) {
            val session = live()
            session.tick(at(30_000))
            val changed = at(30_250, off)
            assertTrue(session.tick(changed))
            assertHidden(session, changed, LinkPhase.Checking)
            session.answered(changed, at(30_400, off), says(PairingState.PENDING, 60))
            val view = session.view(at(30_400, off))
            assertEquals(LinkPhase.Live, view.phase)
            assertNotNull(view.code)
            assertEquals(59, view.leftSecs)
            session.tick(at(89_000, off))
            session.tick(at(89_300, off))
            assertHidden(session, at(89_300, off), LinkPhase.Expired)
        }
    }

    @Test
    fun aClockSetBackDoesNotHelpWithAServerThatNamesNoTime() {
        val session = live()
        session.tick(at(60_000))
        val changed = at(60_250, -HOUR)
        session.tick(changed)
        session.answered(changed, at(60_300, -HOUR), says(PairingState.PENDING))
        assertEquals(29, session.view(at(60_300, -HOUR)).leftSecs)
    }

    @Test
    fun aCodeThatCannotBeCheckedAfterAJumpDoesNotComeBack() {
        val session = live()
        session.tick(at(1_000))
        val changed = at(1_250, HOUR)
        session.tick(changed)
        session.answered(changed, at(1_300, HOUR), refuses(PairingFailure.Unreachable))
        session.tick(at(1_500, HOUR))
        assertHidden(session, at(1_500, HOUR), LinkPhase.Expired)
    }

    @Test
    fun anAnswerFromBeforeAJumpDoesNotShowTheCodeAgain() {
        val session = live()
        val before = at(2_100)
        assertTrue(session.tick(before))
        val changed = at(2_350, 45_000)
        assertTrue(session.tick(changed))
        session.answered(before, changed, says(PairingState.PENDING, 88))
        assertHidden(session, changed, LinkPhase.Checking)
        session.answered(before, changed, says(PairingState.REDEEMED))
        assertHidden(session, changed, LinkPhase.Linked("Pixel 8"))
    }

    @Test
    fun aServerThatCannotBeReachedIsNamedAndTheCodeStaysOpen() {
        val session = live()
        for (nth in 1L..6L) {
            val now = at(nth * 2_250)
            assertTrue("$nth", session.tick(now))
            assertFalse(session.answered(now, now, refuses(PairingFailure.Unreachable)))
            val view = session.view(now)
            assertEquals("$nth", nth > 2, view.unchecked)
            assertNotNull("its time is not over", view.code)
            assertEquals("pair-1", session.open)
        }
        assertTrue(session.checkAgain(at(14_000)))
        assertTrue(session.view(at(14_000)).asking)
        session.answered(at(14_000), at(14_100), says(PairingState.PENDING, 76))
        val view = session.view(at(14_100))
        assertFalse(view.unchecked || view.asking)
        assertEquals(75, view.leftSecs)
    }

    @Test
    fun aQuestionWithoutAnAnswerIsAskedAgain() {
        val session = live()
        assertTrue(session.tick(at(2_100)))
        assertFalse(session.tick(at(4_300)))
        assertFalse("waited long enough", session.tick(at(7_100)))
        assertTrue(session.tick(at(9_100)))
    }

    @Test
    fun aCodeTheServerDoesNotKnowIsCancelledAndTheEndOfTheSessionTakesItAway() {
        val ends = mapOf(
            PairingFailure.Gone to LinkPhase.Cancelled,
            PairingFailure.SignedOut to LinkPhase.Failed(PairingFailure.SignedOut),
        )
        for ((failure, phase) in ends) {
            val session = live()
            session.tick(at(2_100))
            session.answered(at(2_100), at(2_200), refuses(failure))
            assertHidden(session, at(2_200), phase)
            assertNull(session.open)
        }
    }

    @Test
    fun aCodeThatArrivesAfterItsTimeIsNeverShown() {
        val session = LinkDeviceSession.created(code(), sent = at(0), now = at(95_000))
        session.tick(at(95_000))
        assertHidden(session, at(95_000), LinkPhase.Expired)
        assertEquals("pair-1", session.open)
    }

    @Test
    fun tooManyCodesCountDownToTheNextTry() {
        val session = LinkDeviceSession.failed(PairingFailure.TooMany(42), at(0))
        assertEquals(42, session.view(at(0)).leftSecs)
        assertTrue(session.runs(at(41_500)))
        assertFalse(session.tick(at(42_000)))
        assertEquals(0, session.view(at(42_000)).leftSecs)
        assertFalse(session.runs(at(42_000)))
        assertFalse(LinkDeviceSession.failed(PairingFailure.Other, at(0)).runs(at(0)))
    }

    @Test
    fun aCodeIsNotPrinted() {
        val shown = live().view(at(100)).toString()
        assertFalse(shown, "0000-0000" in shown)
    }
}
