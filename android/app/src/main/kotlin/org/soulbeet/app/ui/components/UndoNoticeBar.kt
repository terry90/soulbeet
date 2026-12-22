package org.soulbeet.app.ui.components

import android.os.SystemClock
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.delay
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.UndoHost
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

/** The windows that can show the notice with Undo. */
internal enum class UndoPlace { Page, NowPlaying, Queue, Container }

/** The notice for [place], if that window is the one in front. */
internal fun AppUiState.undoNoticeAt(place: UndoPlace): UndoNotice? {
    val front = when {
        selectedContainer != null -> UndoPlace.Container
        showQueueSheet -> UndoPlace.Queue
        showNowPlayingSheet -> UndoPlace.NowPlaying
        else -> UndoPlace.Page
    }
    return undoNotice.takeIf { place == front }
}

/** Keeps the place of a notice for a moment after it has gone. */
private class RestingPlace {
    private var shown: UndoNotice? = null
    private var untilMs = 0L
    var height = 0

    fun restsUntilMs(notice: UndoNotice?): Long {
        if (notice != null) {
            untilMs = maxOf(untilMs, notice.placeRestsUntilMs)
        } else if (shown != null) {
            untilMs = SystemClock.elapsedRealtime() + UndoHost.PLACE_REST_MS
        }
        shown = notice
        return untilMs
    }
}

/**
 * Says what was done and takes it back. It lies over the screen, so place it with [modifier]. For
 * [UndoHost.PLACE_REST_MS] after a notice has gone its place takes no press.
 */
@Composable
fun UndoNoticeBar(notice: UndoNotice?, onUndo: (key: String) -> Unit, modifier: Modifier = Modifier) {
    val place = remember { RestingPlace() }
    val restsUntilMs = place.restsUntilMs(notice)
    var rests by remember(restsUntilMs) { mutableStateOf(SystemClock.elapsedRealtime() < restsUntilMs) }
    LaunchedEffect(restsUntilMs) {
        delay((restsUntilMs - SystemClock.elapsedRealtime()).coerceAtLeast(0L))
        rests = false
    }
    if (notice == null && !rests) return
    Box(modifier.widthIn(max = 448.dp).fillMaxWidth()) {
        if (notice != null) {
            Notice(notice, onUndo, Modifier.onSizeChanged { place.height = it.height })
        }
        if (rests) {
            val height = with(LocalDensity.current) { place.height.toDp() }
            Box(
                Modifier.fillMaxWidth().height(height).pointerInput(Unit) {
                    awaitPointerEventScope { while (true) awaitPointerEvent() }
                },
            )
        }
    }
}

@Composable
private fun Notice(notice: UndoNotice, onUndo: (key: String) -> Unit, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    key(notice.key, notice.deadlineMs) {
        val arrival = remember { Animatable(0f) }
        val left = remember { (notice.deadlineMs - SystemClock.elapsedRealtime()).coerceAtLeast(0L) }
        val rail = remember { Animatable((left / UndoHost.UNDO_WINDOW_MS.toFloat()).coerceAtMost(1f)) }
        LaunchedEffect(Unit) { arrival.animateTo(1f, tween(160)) }
        LaunchedEffect(Unit) { rail.animateTo(0f, tween(left.toInt(), easing = LinearEasing)) }
        Surface(
            modifier = modifier
                .fillMaxWidth()
                .graphicsLayer {
                    alpha = arrival.value
                    translationY = 8.dp.toPx() * (1f - arrival.value)
                },
            color = colors.surfaceHighest,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderDefault),
            shadowElevation = 6.dp,
        ) {
            Box {
                Row(
                    modifier = Modifier.heightIn(min = 48.dp).padding(start = 16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = notice.message.text(),
                        style = type.body.copy(fontWeight = FontWeight.Medium),
                        color = colors.textPrimary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier
                            .weight(1f)
                            .padding(vertical = 8.dp)
                            .semantics { liveRegion = LiveRegionMode.Polite },
                    )
                    TextButton(
                        onClick = { onUndo(notice.key) },
                        modifier = Modifier.heightIn(min = 48.dp),
                        // Its word ends as far from the edge as the other words start.
                        contentPadding = PaddingValues(start = 12.dp, top = 8.dp, end = 16.dp, bottom = 8.dp),
                        shape = SoulbeetShapes.md,
                        colors = ButtonDefaults.textButtonColors(contentColor = colors.leafText),
                    ) {
                        Text(
                            text = stringResource(R.string.modal_undo),
                            style = type.body.copy(fontSize = 14.sp, fontWeight = FontWeight.SemiBold),
                        )
                    }
                }
                Box(
                    Modifier
                        .align(Alignment.BottomStart)
                        .fillMaxWidth()
                        .height(2.dp)
                        .graphicsLayer {
                            transformOrigin = TransformOrigin(0f, 0.5f)
                            scaleX = rail.value
                        }
                        .background(colors.leafSolid),
                )
            }
        }
    }
}

/** Takes no room of its own and lies over what follows, [top] below what comes before. */
internal fun Modifier.overContent(top: Dp): Modifier = zIndex(1f).layout { measurable, constraints ->
    val placeable = measurable.measure(constraints.copy(minHeight = 0))
    layout(placeable.width, 0) { placeable.place(0, top.roundToPx()) }
}

/** Takes no room of its own either and lies over the end of what comes before. */
internal fun Modifier.overEnd(): Modifier = zIndex(1f).layout { measurable, constraints ->
    val placeable = measurable.measure(constraints.copy(minHeight = 0, maxHeight = Constraints.Infinity))
    layout(placeable.width, 0) { placeable.place(0, -placeable.height) }
}

@Composable
private fun UndoMessage.text(): String = when (this) {
    is UndoMessage.Text -> stringResource(id, title)
    is UndoMessage.Count -> pluralStringResource(id, count, count)
}
