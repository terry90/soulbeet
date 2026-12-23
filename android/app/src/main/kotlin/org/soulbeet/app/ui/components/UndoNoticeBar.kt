package org.soulbeet.app.ui.components

import android.os.SystemClock
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.DialogWindowProvider
import androidx.compose.ui.zIndex
import kotlinx.coroutines.delay
import org.soulbeet.app.R
import org.soulbeet.app.data.UndoHost
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

/** The page and the open sheets that have a place for the notice, as they lie above each other. */
class UndoWindows {
    private val open = mutableStateListOf<Any>()

    /** The page can be drawn after a sheet that was open before, and still lies below it. */
    internal fun add(window: Any, isSheet: Boolean) = open.add(if (isSheet) open.size else 0, window)

    internal fun remove(window: Any) = open.remove(window)

    internal fun isInFront(window: Any) = open.lastOrNull() === window
}

val LocalUndoWindows = staticCompositionLocalOf { UndoWindows() }

/** Whether the window this is drawn in lies in front, which is the one that was opened last. */
@Composable
private fun isInFront(): Boolean {
    val windows = LocalUndoWindows.current
    val window = remember { Any() }
    val isSheet = LocalView.current.parent is DialogWindowProvider
    DisposableEffect(windows) {
        windows.add(window, isSheet)
        onDispose { windows.remove(window) }
    }
    return windows.isInFront(window)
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
 * Says what was done and takes it back. Every window with a place for it gets the notice, and the
 * one in front shows it. It lies over the screen, so place it with [modifier]. For
 * [UndoHost.PLACE_REST_MS] after a notice has gone its place takes no press.
 */
@Composable
fun UndoNoticeBar(undoNotice: UndoNotice?, onUndo: (key: String) -> Unit, modifier: Modifier = Modifier) {
    val notice = undoNotice.takeIf { isInFront() }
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
                val undo: @Composable () -> Unit = {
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
                if (notice.message is UndoMessage.OneStar) {
                    OneStarNotice(notice.message, undo)
                } else WordsAndButton {
                    Message(notice.message, Modifier.padding(start = 16.dp, top = 8.dp, bottom = 8.dp))
                    undo()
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

/** With large letters the button goes below the words before it leaves them no room. */
@Composable
private fun WordsAndButton(content: @Composable () -> Unit) {
    val letter = LocalSoulbeetTypography.current.body.fontSize
    Layout(content) { (words, button), constraints ->
        val undo = button.measure(constraints.copy(minWidth = 0, minHeight = 0))
        val start = 16.dp.roundToPx()
        val beside = constraints.maxWidth - undo.width
        // Twelve times the size in sp grows less than the size itself, as large letters do.
        val isBelow = beside - start < letter.roundToPx() * 12
        val room = if (isBelow) constraints.maxWidth - start else beside
        val message = words.measure(Constraints.fixedWidth(room))
        val height = if (isBelow) message.height + undo.height else maxOf(message.height, undo.height)
        layout(constraints.maxWidth, height) {
            message.place(0, if (isBelow) 0 else (height - message.height) / 2)
            undo.place(constraints.maxWidth - undo.width, if (isBelow) message.height else (height - undo.height) / 2)
        }
    }
}

/** Takes no room of its own and lies over what follows, [top] below what comes before. */
internal fun Modifier.overContent(top: Dp): Modifier = zIndex(1f).layout { measurable, constraints ->
    val placeable = measurable.measure(constraints.copy(minHeight = 0).offset(vertical = -top.roundToPx()))
    layout(placeable.width, 0) { placeable.place(0, top.roundToPx()) }
}

/** Takes no room of its own either and lies over the end of what comes before. */
internal fun Modifier.overEnd(): Modifier = zIndex(1f).layout { measurable, constraints ->
    val placeable = measurable.measure(constraints.copy(minHeight = 0, maxHeight = Constraints.Infinity))
    layout(placeable.width, 0) { placeable.place(0, -placeable.height) }
}

/** Two lines of words. Only the name of the song is shortened, and a screen reader hears all of it. */
@Composable
private fun Message(message: UndoMessage, modifier: Modifier) {
    val style = LocalTextStyle.current.merge(LocalSoulbeetTypography.current.body).copy(fontWeight = FontWeight.Medium)
    BoxWithConstraints(modifier) {
        val measurer = rememberTextMeasurer()
        val fontScale = LocalDensity.current.fontScale
        val (whole, shown) = when (message) {
            is UndoMessage.Count -> pluralStringResource(message.id, message.count, message.count).let { it to it }
            is UndoMessage.Text -> {
                val words = stringResource(message.id)
                val name = remember(message, words, style, constraints.maxWidth, LocalDensity.current) {
                    val room = Constraints(maxWidth = constraints.maxWidth)
                    // With the largest letters a third line still says which song it is.
                    fittingName(
                        message.title,
                        lines = { measurer.measure(words.format(it), style, constraints = room).lineCount },
                        room = if (fontScale >= 1.8f) 3 else 2,
                    )
                }
                words.format(message.title) to words.format(name)
            }
            is UndoMessage.OneStar -> stringResource(message.sentence, message.title).let { it to it }
        }
        Text(
            text = shown,
            style = style,
            color = LocalSoulbeetColors.current.textPrimary,
            modifier = Modifier.semantics {
                liveRegion = LiveRegionMode.Polite
                if (shown != whole) contentDescription = whole
            },
        )
    }
}

/**
 * [title], or as much of it as leaves the message two lines. With large letters the other words may
 * need more of them, and then it gets no more than they do with a very short name. [lines] counts
 * them for a name.
 */
internal fun fittingName(title: String, lines: (name: String) -> Int, room: Int = 2): String {
    fun shortened(length: Int) =
        title.take(if (title[length - 1].isHighSurrogate()) length - 1 else length).trimEnd() + "…"
    if (title.length <= SHORT_NAME) return title
    val wanted = maxOf(room, lines(shortened(SHORT_NAME)))
    if (lines(title) <= wanted) return title
    var fits = SHORT_NAME
    var tooLong = title.length
    while (tooLong - fits > 1) {
        val middle = (fits + tooLong) / 2
        if (lines(shortened(middle)) <= wanted) fits = middle else tooLong = middle
    }
    return shortened(fits)
}

private const val SHORT_NAME = 8

/** What the end of a list leaves free, so that the notice never covers the last row for good. */
class UndoRoom(least: Dp, private val density: Density) {
    /** It never shrinks, so that nothing moves when a notice goes. */
    var height by mutableStateOf(least)
        private set

    fun fit(notice: Int) {
        height = maxOf(height, with(density) { notice.toDp() })
    }
}

@Composable
fun rememberUndoRoom(least: Dp): UndoRoom {
    val density = LocalDensity.current
    return remember(density) { UndoRoom(least, density) }
}

/** Makes [room] as high as the notice with the margins that follow. */
fun Modifier.fitsInto(room: UndoRoom): Modifier = onSizeChanged { room.fit(it.height) }
