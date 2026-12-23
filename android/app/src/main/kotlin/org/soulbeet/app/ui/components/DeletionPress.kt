package org.soulbeet.app.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val WAIT_MS = 500L
private val PressKeys = setOf(Key.Enter, Key.NumPadEnter, Key.DirectionCenter, Key.Spacebar)

/** [over] once nothing has restarted it for half a second. */
private class Rest(private val scope: CoroutineScope, over: Boolean) {
    var over = over
        private set
    private var timer: Job? = null

    fun stop() {
        over = false
        timer?.cancel()
    }

    fun restart() {
        stop()
        timer = scope.launch {
            delay(WAIT_MS)
            over = true
        }
    }
}

/** Every press on a page, wherever it lands. */
internal class PagePresses(scope: CoroutineScope) {
    private val rest = Rest(scope, over = false).apply { restart() }

    /** Nothing was pressed in the half second before the press that is down now. */
    var quietBefore = false
        private set
    var heard by mutableStateOf(false)
        private set
    val quiet get() = rest.over

    val listener = Modifier.onPresses(
        down = {
            quietBefore = rest.over
            heard = true
            rest.stop()
        },
        up = rest::restart,
    )

    fun pressed() {
        heard = true
        rest.restart()
    }
}

@Composable
internal fun rememberPagePresses(): PagePresses {
    val scope = rememberCoroutineScope()
    return remember { PagePresses(scope) }
}

/**
 * When a press on a control that lets files be deleted counts. Turning deletion on takes a control
 * that has stood still for half a second, and as long without a press on anything. Turning it off
 * only has to be half a second away from the last press on the same control. The website and the
 * desktop app have the same rule in `deletion_press.rs`.
 */
internal class DeletionPress(scope: CoroutineScope, private val page: PagePresses) {
    private class Press(val quiet: Boolean, val still: Boolean, val alone: Boolean)

    private val still = Rest(scope, over = false).apply { restart() }
    private val alone = Rest(scope, over = true)
    private var held: Press? = null
    private var place = Offset.Unspecified

    /** For the control itself, outside of what makes it clickable. */
    val modifier = Modifier
        .onGloballyPositioned {
            val at = it.positionInWindow()
            if (place == Offset.Unspecified || (at - place).getDistance() >= 1f) {
                place = at
                still.restart()
            }
        }
        .onPresses(
            down = {
                held = Press(page.quietBefore, still.over, alone.over)
                alone.stop()
            },
            up = alone::restart,
            done = { held = null },
        )

    fun changed() = still.restart()

    fun counts(turnsOn: Boolean): Boolean {
        // A screen reader presses without a finger or a key.
        val press = held ?: Press(page.quiet, still.over, alone.over).also {
            page.pressed()
            alone.restart()
        }
        held = null
        return if (turnsOn) press.quiet && press.still && still.over else press.alone
    }
}

/** [turnsOn] is what the next press would do. The control starts anew when that changes. */
@Composable
internal fun rememberDeletionPress(page: PagePresses, turnsOn: Boolean?): DeletionPress {
    val scope = rememberCoroutineScope()
    val press = remember(page) { DeletionPress(scope, page) }
    LaunchedEffect(turnsOn) { press.changed() }
    return press
}

/** Hears presses before what is pressed does. [done] comes after it, for a finger only. */
private fun Modifier.onPresses(down: () -> Unit, up: () -> Unit, done: () -> Unit = {}): Modifier = this
    .pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                when (awaitPointerEvent(PointerEventPass.Initial).type) {
                    PointerEventType.Press -> down()
                    PointerEventType.Release -> {
                        up()
                        awaitPointerEvent(PointerEventPass.Final)
                        done()
                    }
                }
            }
        }
    }
    .onPreviewKeyEvent {
        when {
            it.key !in PressKeys -> Unit
            it.type == KeyEventType.KeyUp -> up()
            it.type == KeyEventType.KeyDown && !it.isRepeated -> down()
        }
        false
    }

private val KeyEvent.isRepeated get() = nativeKeyEvent.repeatCount > 0
