package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.ui.undoNoticePlace

/** What the Undo notice of a page must not lie on, in the window. */
class KeptFree {
    var place: Rect? = null
}

val LocalKeptFree = staticCompositionLocalOf { KeptFree() }

/** The Undo notice of the page never covers this. */
internal fun Modifier.keptFree(): Modifier = composed {
    val free = LocalKeptFree.current
    DisposableEffect(free) { onDispose { free.place = null } }
    onGloballyPositioned { free.place = it.boundsInWindow() }
}

/**
 * The Undo notice of a page. Where it would cover what the page keeps free it stands under the title
 * bar, as in the full player. It is placed once: nothing that scrolls or comes later moves it.
 */
@Composable
internal fun PageUndoNotice(notice: UndoNotice?, onUndo: (key: String) -> Unit, page: PaddingValues) {
    if (notice == null) return
    val free = LocalKeptFree.current
    key(notice.key, notice.deadlineMs) {
        val stands = remember { arrayOfNulls<Boolean>(1) }
        Layout(
            content = { UndoNoticeBar(notice, onUndo, Modifier.undoNoticePlace(page)) },
            modifier = Modifier.fillMaxSize(),
        ) { (bar), constraints ->
            val placed = bar.measure(constraints.copy(minWidth = 0, minHeight = 0))
            val low = constraints.maxHeight - placed.height
            val under = (page.calculateTopPadding() + 4.dp).roundToPx()
            layout(constraints.maxWidth, constraints.maxHeight) {
                val high = stands[0] ?: coordinates?.positionInWindow()?.let { at ->
                    val top = at.y + low
                    val bottom = at.y + constraints.maxHeight - (page.calculateBottomPadding() + 16.dp).toPx()
                    val control = free.place
                    control != null && !control.isEmpty && control.top < bottom && control.bottom > top
                }?.also { stands[0] = it } ?: false
                placed.place((constraints.maxWidth - placed.width) / 2, if (high) under else low)
            }
        }
    }
}
