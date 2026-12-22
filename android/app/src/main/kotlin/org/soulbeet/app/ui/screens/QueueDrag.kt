package org.soulbeet.app.ui.screens

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LocalPinnableContainer
import androidx.compose.ui.layout.PinnableContainer
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

private const val SETTLE_MS = 120

/** How long a dropped row waits for the player to answer with the new order. */
private const val ANSWER_MS = 600L

/**
 * A row under the finger. It is drawn over the list, where the others only give way, so that a drag
 * that ends without a drop leaves nothing to undo.
 */
@Stable
internal class QueueDragState(private val list: LazyListState, sections: QueueSections) {
    private class Held(val row: QueueRow, val order: List<String>, val height: Int)

    var sections by mutableStateOf(sections)
    private var held by mutableStateOf<Held?>(null)
    private var dropped by mutableStateOf<Int?>(null)

    val row: QueueRow? get() = held?.row
    var top by mutableFloatStateOf(0f)
        private set

    /** The queue is still the one the row was taken from. */
    val isHolding: Boolean by derivedStateOf { held?.let { it.order == this.sections.order } == true }

    private val target: Int? by derivedStateOf {
        val from = held?.takeIf { isHolding } ?: return@derivedStateOf null
        dropped ?: this.sections.moveRange(from.row)?.let { range ->
            dropPlace(from.row.at, range, top + from.height / 2f, bounds())
        }
    }

    private fun bounds(): List<RowBounds> {
        val places = sections.movable.associate { it.key to it.at }
        return list.layoutInfo.visibleItemsInfo.mapNotNull { item ->
            places[item.key]?.let { RowBounds(at = it, top = item.offset, height = item.size) }
        }
    }

    /** False when the row cannot be taken. */
    fun take(row: QueueRow): Boolean {
        val item = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == row.key } ?: return false
        if (held != null || sections.moveRange(row) == null) return false
        dropped = null
        top = item.offset.toFloat()
        held = Held(row, sections.order, item.size)
        return true
    }

    fun dragBy(pixels: Float) {
        if (dropped == null) top += pixels
    }

    fun cancel() {
        held = null
    }

    /** Another change of the queue ends a drag that has not been dropped yet. */
    fun cancelIfStale() {
        if (held != null && dropped == null && !isHolding) cancel()
    }

    suspend fun drop(move: (row: QueueRow, to: Int) -> Unit) {
        val from = held ?: return
        val to = target ?: return cancel()
        val rest = bounds().firstOrNull { it.at == to }
        dropped = to
        if (to != from.row.at) move(from.row, to)
        if (rest != null) {
            val end = if (to > from.row.at) rest.top + rest.height - from.height else rest.top
            animate(top, end.toFloat(), animationSpec = tween(SETTLE_MS)) { value, _ -> top = value }
        }
        if (to != from.row.at) withTimeoutOrNull(ANSWER_MS) { snapshotFlow { isHolding }.first { !it } }
        if (held === from) cancel()
    }

    /** Scrolls while the row is held near an end of the list. */
    suspend fun scrollAtEdges(edge: Float) {
        while (true) {
            snapshotFlow { !isUnderFinger || beyond(edge) != 0f }.first { it }
            if (!isUnderFinger) return
            withFrameNanos {}
            val heldAt = top
            if (list.scrollBy((beyond(edge) / 4).coerceIn(-edge / 2, edge / 2)) == 0f) {
                // The list ends here.
                snapshotFlow { !isUnderFinger || top != heldAt }.first { it }
            }
        }
    }

    private val isUnderFinger: Boolean get() = held != null && dropped == null

    /** How far the row reaches into the parts of the list where holding it scrolls. */
    private fun beyond(edge: Float): Float {
        val height = held?.height ?: return 0f
        val bottom = list.layoutInfo.viewportSize.height - edge
        return when {
            top < edge -> top - edge
            top + height > bottom -> top + height - bottom
            else -> 0f
        }
    }

    /** How far the part of the list named [key] gives way, in pixels. */
    fun shiftOf(key: String, layoutOrder: List<String>): Int {
        val from = held ?: return 0
        val to = target ?: return 0
        val end = layoutOrder.indexOf(sections.movable.firstOrNull { it.at == to }?.key)
        val start = layoutOrder.indexOf(from.row.key)
        return when (layoutOrder.indexOf(key)) {
            in (start + 1)..end -> -from.height
            in end until start -> from.height
            else -> 0
        }
    }
}

/** Once the new order is there, rows are where they belong and must not slide back first. */
@Composable
internal fun Modifier.givesWay(drag: QueueDragState, key: String, layoutOrder: List<String>): Modifier {
    val shift by remember(drag, key, layoutOrder) { derivedStateOf { drag.shiftOf(key, layoutOrder) } }
    val still = !drag.isHolding
    val shown by animateFloatAsState(
        targetValue = shift.toFloat(),
        animationSpec = if (still) snap() else tween(SETTLE_MS),
        label = "queueRowShift",
    )
    return graphicsLayer { translationY = if (still) 0f else shown }
}

/** Keeps its row in the list while it is dragged: the gesture would end where the row scrolls away. */
@Composable
internal fun Modifier.dragHandle(
    onTake: () -> Boolean,
    onDrag: (Float) -> Unit,
    onDrop: () -> Unit,
    onCancel: () -> Unit,
): Modifier {
    val take by rememberUpdatedState(onTake)
    val drag by rememberUpdatedState(onDrag)
    val drop by rememberUpdatedState(onDrop)
    val cancel by rememberUpdatedState(onCancel)
    val container by rememberUpdatedState(LocalPinnableContainer.current)
    val pin = remember { arrayOfNulls<PinnableContainer.PinnedHandle>(1) }
    var dragging by remember { mutableStateOf(false) }
    fun letGo() {
        dragging = false
        pin[0]?.release()
        pin[0] = null
    }
    DisposableEffect(Unit) {
        onDispose {
            if (dragging) cancel()
            letGo()
        }
    }
    return pointerInput(Unit) {
        detectVerticalDragGestures(
            onDragStart = {
                dragging = take()
                if (dragging) pin[0] = container?.pin()
            },
            onVerticalDrag = { change, by ->
                change.consume()
                if (dragging) drag(by)
            },
            onDragEnd = {
                if (dragging) drop()
                letGo()
            },
            onDragCancel = {
                if (dragging) cancel()
                letGo()
            },
        )
    }
}
