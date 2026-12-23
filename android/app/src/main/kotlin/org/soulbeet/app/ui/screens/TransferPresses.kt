package org.soulbeet.app.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.changedToDown
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.soulbeet.core.FfiTransferAction

// Rows go, come and change while a finger is on its way to them. What it hits then is not what it
// was meant for.

/** How long what moved cannot be pressed. */
internal const val HOLD_MS = 500L

/** What is scrolled as one. It stands on the lower edge, so what comes at its end moves all above it. */
internal class PressGround(val scope: CoroutineScope) {
    var content: LayoutCoordinates? = null

    /** A button that comes from now on was not there before. */
    var isShown = false
}

/** Without one, nothing is held. */
internal val LocalPressGround = staticCompositionLocalOf<PressGround?> { null }

@Composable
internal fun rememberPressGround(): PressGround {
    val scope = rememberCoroutineScope()
    val ground = remember { PressGround(scope) }
    LaunchedEffect(ground) {
        while (ground.content == null) withFrameNanos {}
        ground.isShown = true
    }
    return ground
}

private class Stand(val inContent: Offset, val height: Int, val onScreen: Offset)

/** Of one button, for a moment after it came, moved on the screen or began to do something else. */
internal class Hold(private val ground: PressGround?) {
    var isOn = false
        private set
    private var ending: Job? = null
    private var stand: Stand? = null
    private var act: Any? = null

    fun does(what: Any?) {
        if (act != null && act != what) start()
        act = what
    }

    /** A scroll and a pulled sheet move it too, but nothing in the content. */
    fun placed(at: LayoutCoordinates) {
        val content = ground?.content ?: return
        val now = Stand(content.localPositionOf(at, Offset.Zero), content.size.height, at.positionInWindow())
        val before = stand
        stand = now
        val moved = when {
            before == null -> ground.isShown
            before.inContent == now.inContent && before.height == now.height -> false
            else -> before.onScreen != now.onScreen
        }
        if (moved) start()
    }

    private fun start() {
        val scope = ground?.scope ?: return
        isOn = true
        ending?.cancel()
        ending = scope.launch {
            delay(HOLD_MS)
            isOn = false
        }
    }
}

/** [does] is what a press on it does, where that can change. */
@Composable
internal fun rememberHold(does: Any? = null, ground: PressGround? = LocalPressGround.current): Hold {
    val hold = remember(ground) { Hold(ground) }
    SideEffect { hold.does(does) }
    return hold
}

/** A finger works nothing in it while it is on [hold]. Keys and TalkBack do, and a scroll goes on. */
internal fun Modifier.passedOver(hold: Hold): Modifier = passedOver(hold) { hold.isOn }

internal fun Modifier.passedOver(key: Any, isHeld: () -> Boolean): Modifier = pointerInput(key) {
    awaitPointerEventScope {
        var scrolls = false
        while (true) {
            val event = awaitPointerEvent(PointerEventPass.Initial)
            if (event.changes.none { it.previousPressed }) scrolls = false
            if (event.type == PointerEventType.Move) {
                scrolls = scrolls || awaitPointerEvent(PointerEventPass.Final).changes.any { it.isConsumed }
            } else if (isHeld() && !scrolls) {
                event.changes.forEach { if (it.changedToDown() || it.changedToUp()) it.consume() }
            }
        }
    }
}

internal fun Modifier.heldAfterMoves(hold: Hold): Modifier =
    onGloballyPositioned(hold::placed).passedOver(hold)

/**
 * The entries of an open menu: those it was [opened] with, in their places, each with whether it is
 * [offered] still. Like `open_menu` of the other clients.
 */
internal fun openMenu(
    opened: List<FfiTransferAction>,
    offered: List<FfiTransferAction>,
): List<Pair<FfiTransferAction, Boolean>> = opened.map { it to (it in offered) }
