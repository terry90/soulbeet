package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.ui.undoNoticePlace

/** What the Undo notice of a page must not lie on, in a window of this size. */
class KeptFree {
    internal var place by mutableStateOf<Pair<IntSize, Rect>?>(null)
}

val LocalKeptFree = staticCompositionLocalOf { KeptFree() }

/** The Undo notice of the page never covers this. */
internal fun Modifier.keptFree(): Modifier = composed {
    val free = LocalKeptFree.current
    DisposableEffect(free) { onDispose { free.place = null } }
    onGloballyPositioned { free.place = it.findRootCoordinates().size to it.boundsInWindow() }
}

/** How much of [control] a notice hides that leaves less than [gap] beside it. */
private fun Rect.hides(control: Rect, gap: Float): Float {
    val over = inflate(gap).intersect(control)
    return if (control.isEmpty || over.isEmpty) 0f else over.height
}

/**
 * The Undo notice of a page. Where it would cover what the page keeps free it stands under the title
 * bar, as in the full player, unless it would cover more there. It is placed once for a page and a
 * window: nothing that scrolls or comes later moves it. [onBar] hears how high it is at the lower
 * end of the page, and nothing while it is not there. [onHigh] hears where it stands under the title
 * bar, in the window.
 */
@Composable
internal fun PageUndoNotice(
    undoNotice: UndoNotice?,
    onUndo: (key: String) -> Unit,
    page: PaddingValues,
    of: Any = Unit,
    onBar: (Dp) -> Unit = {},
    onHigh: (Rect?) -> Unit = {},
) {
    val free = LocalKeptFree.current
    // The place of a notice that is gone rests for a moment.
    val last = remember { arrayOfNulls<UndoNotice>(1) }
    if (undoNotice != null) last[0] = undoNotice
    key(last[0]?.key, last[0]?.deadlineMs, of) {
        val decided = remember { arrayOfNulls<Pair<IntSize, Boolean>>(1) }
        Layout(
            content = { UndoNoticeBar(undoNotice, onUndo, Modifier.undoNoticePlace(page)) },
            modifier = Modifier.fillMaxSize(),
        ) { bars, constraints ->
            val bar = bars.firstOrNull()
                ?: return@Layout layout(constraints.maxWidth, constraints.maxHeight) {
                    onBar(0.dp)
                    onHigh(null)
                }
            val placed = bar.measure(constraints.copy(minWidth = 0, minHeight = 0))
            val low = constraints.maxHeight - placed.height
            val under = (page.calculateTopPadding() + 4.dp).roundToPx()
            layout(constraints.maxWidth, constraints.maxHeight) {
                val left = (constraints.maxWidth - placed.width) / 2
                val here = coordinates
                val window = here?.findRootCoordinates()?.size
                val (seenIn, control) = free.place ?: (null to Rect.Zero)
                val side = 16.dp.toPx()
                val height = placed.height - (page.calculateBottomPadding() + 16.dp).toPx()
                fun from(top: Int) = Rect(
                    Offset(left + side, top.toFloat()),
                    Size(placed.width - side * 2, height),
                ).translate(here?.positionInWindow() ?: Offset.Zero)
                // The control tells its place after it was laid out: in a window that turned, a moment later.
                if (window != null && seenIn == window && decided[0]?.first != window) {
                    val gap = 8.dp.toPx()
                    decided[0] = window to (from(under).hides(control, gap) < from(low).hides(control, gap))
                }
                val high = decided[0]?.takeIf { it.first == window }?.second ?: false
                onBar(if (high) 0.dp else height.toDp())
                onHigh(if (high) from(under) else null)
                placed.place(left, if (high) under else low)
            }
        }
    }
}

/**
 * The lower end of a page: what can be undone, and [message] above it, so that neither covers or moves
 * the other. [high] is where Undo stands instead of there, for what is said at the top.
 */
@Composable
internal fun PageNotices(
    undoNotice: UndoNotice?,
    onUndo: (key: String) -> Unit,
    page: PaddingValues,
    of: Any,
    high: MutableState<Rect?> = remember { mutableStateOf(null) },
    message: @Composable () -> Unit,
) {
    var undoBar by remember { mutableStateOf(0.dp) }
    PageUndoNotice(undoNotice, onUndo, page, of, onBar = { undoBar = it }, onHigh = { high.value = it })
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
        Box(Modifier.undoNoticePlace(page).padding(bottom = if (undoBar > 0.dp) undoBar + 8.dp else 0.dp)) { message() }
    }
}
