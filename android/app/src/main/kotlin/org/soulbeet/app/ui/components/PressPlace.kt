package org.soulbeet.app.ui.components

import android.os.SystemClock

/** A double tap, or a second one because the first seemed slow, is over by then. */
private const val SAME_PRESS_MS = 500L

/**
 * A place that holds one button after another, such as Play mix where Reset filters stood. A press
 * that follows the last one there this soon was meant for what stood there before.
 */
internal class PressPlace(private val now: () -> Long = SystemClock::uptimeMillis) {
    private var last: Long? = null

    /** Takes every press on the place, also one that does nothing, and says whether it counts. */
    fun press(): Boolean {
        val at = now()
        val since = last?.let { at - it }
        last = at
        return since == null || since >= SAME_PRESS_MS
    }
}
