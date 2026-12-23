package org.soulbeet.app

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.UndoHost
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoOffer

@OptIn(ExperimentalCoroutinesApi::class)
class UndoHostTest {
    private val done = mutableListOf<String>()

    private fun TestScope.host(timerScope: CoroutineScope = backgroundScope) = UndoHost(
        timerScope = timerScope,
        commitScope = backgroundScope,
        clockMs = { testScheduler.currentTime },
    )

    private fun offer(key: String, group: String? = null, alone: Boolean = false) = UndoOffer(
        key = key,
        message = UndoMessage.Text(0, key),
        group = group,
        alone = alone,
        onUndo = { done += "undo $key" },
        onCommit = { done += "commit $key" },
        onLeave = {
            done += "leave $key"
            delay(if (key == "silent") 60_000 else 300)
            done += "left $key"
        },
    )

    @Test
    fun undoInTimeCommitsNothingAndWorksOnce() = runTest {
        val host = host()
        host.offer(offer("a"))
        advanceTimeBy(4_999)
        assertTrue(host.undo("a"))
        assertFalse(host.undo("a"))
        assertNull(host.notice.value)
        advanceTimeBy(20_000)
        assertEquals(listOf("undo a"), done)
    }

    @Test
    fun aLateTapDoesNothingAndTheActionCommitsOnce() = runTest {
        val host = host()
        host.offer(offer("a"))
        // The clock is there before the timer has run.
        testScheduler.advanceTimeBy(5_000)
        assertFalse(host.undo("a"))
        runCurrent()
        assertFalse(host.undo("a"))
        advanceTimeBy(20_000)
        assertEquals(listOf("commit a"), done)
    }

    @Test
    fun aNoticeBehindOneThatHasGoneRestsForAMoment() = runTest {
        val host = host()
        host.offer(offer("a"))
        advanceTimeBy(1_000)
        host.offer(offer("b"))
        assertEquals("nothing has gone yet", 0L, host.notice.value?.placeRestsUntilMs)
        host.undo("b")
        assertEquals("a", host.notice.value?.key)
        assertEquals(1_500L, host.notice.value?.placeRestsUntilMs)
    }

    @Test
    fun severalRunOnTheirOwnDeadlinesWithTheNewestOnTop() = runTest {
        val host = host()
        host.offer(offer("a"))
        advanceTimeBy(3_000)
        host.offer(offer("b"))
        assertEquals("b", host.notice.value?.key)
        assertEquals(8_000L, host.notice.value?.deadlineMs)
        advanceTimeBy(2_001)
        assertEquals(listOf("commit a"), done)
        assertEquals("b", host.notice.value?.key)
        host.offer(offer("c"))
        assertTrue(host.undo("c"))
        assertEquals("the one behind it comes back with the time it has left", 8_000L, host.notice.value?.deadlineMs)
        advanceTimeBy(3_000)
        assertEquals(listOf("commit a", "undo c", "commit b"), done)
        assertNull(host.notice.value)
    }

    @Test
    fun anActionThatStandsAloneCommitsTheOneBeforeIt() = runTest {
        val host = host()
        host.offer(offer("queue", group = "queue"))
        host.offer(offer("a", group = "removals", alone = true))
        host.offer(offer("b", group = "removals", alone = true))
        runCurrent()
        assertEquals(listOf("commit a"), done)
        host.offer(offer("b", group = "removals", alone = true))
        runCurrent()
        assertEquals(listOf("commit a", "commit b"), done)
        assertTrue(host.undo("queue"))
    }

    @Test
    fun withdrawnActionsNeitherUndoNorCommit() = runTest {
        val host = host()
        host.offer(offer("a", group = "queue"))
        host.offer(offer("b", group = "queue"))
        host.offer(offer("c"))
        host.withdrawGroup("queue")
        assertFalse(host.undo("a"))
        host.withdraw("c")
        advanceTimeBy(20_000)
        assertEquals(emptyList<String>(), done)
    }

    @Test
    fun aTapAfterTheDeviceSleptEndsTheNotice() = runTest {
        var slept = 0L
        val host = UndoHost(backgroundScope, backgroundScope) { testScheduler.currentTime + slept }
        host.offer(offer("a"))
        advanceTimeBy(1_000)
        slept = 60_000
        assertFalse(host.undo("a"))
        assertNull(host.notice.value)
        advanceTimeBy(20_000)
        assertEquals(listOf("commit a"), done)
    }

    @Test
    fun whatIsOpenLeavesWithTheScreenAndNobodyWaitsLongerThanTwoSeconds() = runTest {
        val screen = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        val host = host(timerScope = screen)
        host.offer(offer("a"))
        host.offer(offer("silent"))
        val asked = testScheduler.currentTime
        val leaving = host.leave()
        assertNull(host.notice.value)
        screen.cancel()
        leaving.join()
        assertEquals(UndoHost.LEAVE_LIMIT_MS, testScheduler.currentTime - asked)
        advanceTimeBy(90_000)
        assertEquals(listOf("leave a", "leave silent", "left a"), done)
    }
}
