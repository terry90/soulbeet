package org.soulbeet.app

import android.os.Looper
import java.time.Duration
import org.junit.Assert.assertTrue
import org.robolectric.Shadows.shadowOf

/**
 * Runs [pass] until [done]. It gives up by the clock and not after a number of rounds, because a
 * slow machine needs more of them for the same work on other threads.
 */
fun awaitDone(done: () -> Boolean, pass: () -> Unit): Boolean {
    val end = System.nanoTime() + Duration.ofSeconds(20).toNanos()
    while (!done()) {
        if (System.nanoTime() > end) return false
        pass()
        Thread.sleep(4L)
    }
    return true
}

/** [awaitDone] while the time of the main thread goes on by [stepMs] a round, for [mostMs] at most. */
fun waitForPlayer(
    what: String,
    stepMs: Long,
    mostMs: Long,
    pass: (Long) -> Unit = { shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(it)) },
    done: () -> Boolean,
) {
    var passed = 0L
    val reached = awaitDone(done) {
        if (passed < mostMs) pass(stepMs) else shadowOf(Looper.getMainLooper()).idle()
        passed += stepMs
    }
    assertTrue(what, reached)
}
