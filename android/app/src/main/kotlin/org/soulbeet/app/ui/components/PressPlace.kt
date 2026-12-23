package org.soulbeet.app.ui.components

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.KeyboardShortcutGroup
import android.view.Menu
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.inspector.WindowInspector
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.window.DialogWindowProvider
import java.util.WeakHashMap

/** A double tap, or a second one because the first seemed slow, is over by then. */
private const val SAME_PRESS_MS = 500L

/**
 * A place that holds one button after another, such as Play mix where Reset filters stood. A press
 * whose finger or key went down this soon after the last one there was meant for what stood there
 * before, however long it is held.
 */
internal class PressPlace {
    private var last: Long? = null
    private var moving = false

    /** Takes every press on the place, also one that does nothing, and says whether it counts. */
    fun press(): Boolean {
        val now = SystemClock.uptimeMillis()
        val began = PressUnderWay.began ?: now
        val since = last?.let { began - it }
        last = now
        PressUnderWay.followWindows()
        return !moving && (since == null || since >= SAME_PRESS_MS)
    }

    /** Something else stands there now. */
    fun changed() {
        last = SystemClock.uptimeMillis()
    }

    /** No press counts until what [move] does under the finger has come to rest. */
    suspend fun whileMoving(move: suspend () -> Unit) {
        moving = true
        try {
            move()
        } finally {
            moving = false
            changed()
        }
    }
}

/** How long the press that is under way is held already, for a rule like that of [PressPlace] in the core. */
internal fun pressHeldMs(): ULong {
    val began = PressUnderWay.began ?: return 0uL
    return (SystemClock.uptimeMillis() - began).coerceAtLeast(0).toULong()
}

/** What it stands in tells [pressHeldMs] from the first press on. */
@Composable
internal fun FollowPresses() = LaunchedEffect(Unit) { PressUnderWay.followWindows() }

/** Tells a click when its finger or key went down, which `onClick` does not say. */
private object PressUnderWay {
    /** Null for a click without either, as a screen reader sends it. */
    var began: Long? = null
        private set

    private val followed = WeakHashMap<Window, Unit>()

    /** What a press opens can stand in a window of its own, which comes a few frames later. */
    fun followWindows(until: Long = SystemClock.uptimeMillis() + SAME_PRESS_MS) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        for (window in WindowInspector.getGlobalWindowViews().mapNotNull { it.window() }) {
            if (window in followed) continue
            window.callback = Followed(window.callback ?: continue)
            followed[window] = Unit
        }
        if (SystemClock.uptimeMillis() < until) {
            Handler(Looper.getMainLooper()).postDelayed({ followWindows(until) }, 16)
        }
    }

    private class Followed(private val inner: Window.Callback) : Window.Callback by inner {
        override fun dispatchTouchEvent(event: MotionEvent) = during(event.downTime) { inner.dispatchTouchEvent(event) }

        override fun dispatchKeyEvent(event: KeyEvent) = during(event.downTime) { inner.dispatchKeyEvent(event) }

        // Kotlin does not hand on the default methods of a Java interface.
        override fun onProvideKeyboardShortcuts(data: MutableList<KeyboardShortcutGroup>?, menu: Menu?, deviceId: Int) =
            inner.onProvideKeyboardShortcuts(data, menu, deviceId)

        override fun onPointerCaptureChanged(hasCapture: Boolean) = inner.onPointerCaptureChanged(hasCapture)
    }

    private fun during(down: Long, handle: () -> Boolean): Boolean {
        val outer = began
        began = down
        return try {
            handle()
        } finally {
            began = outer
        }
    }
}

/** The window of an activity, a dialog or a sheet. A dropdown has none. */
private fun View.window(): Window? {
    val content = findViewById<ViewGroup>(android.R.id.content)?.getChildAt(0) ?: return null
    return (content as? DialogWindowProvider)?.window ?: content.context.activity()?.window
}

private tailrec fun Context.activity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.activity()
    else -> null
}
