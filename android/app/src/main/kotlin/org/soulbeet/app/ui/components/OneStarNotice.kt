package org.soulbeet.app.ui.components

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography

/** Opens the setting for one-star deletion. */
val LocalOpenOneStarDeletion = staticCompositionLocalOf<(() -> Unit)?> { null }

@get:StringRes
internal val UndoMessage.OneStar.sentence: Int
    get() = if (certain) R.string.undo_one_star else R.string.undo_one_star_unknown

/**
 * One star, when the file of the song may be deleted for it. Two lines are always kept for the
 * sentence. A long title is shortened inside it, the warning never is.
 */
@Composable
internal fun OneStarNotice(message: UndoMessage.OneStar, undo: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val open = LocalOpenOneStarDeletion.current
    val context = LocalContext.current
    val words = rememberScrollState()
    BoxWithConstraints {
        val isLimited = constraints.hasBoundedHeight
        Column {
            BoxWithConstraints(
                // Where even the shortened sentence is too high, it scrolls and Undo stays in view.
                Modifier
                    .then(if (isLimited) Modifier.weight(1f, fill = false).verticalScroll(words) else Modifier)
                    .fillMaxWidth()
                    .padding(start = 16.dp, end = 16.dp, top = 12.dp),
            ) {
                val measurer = rememberTextMeasurer()
                val style = type.body
                val width = constraints.maxWidth
                val shown = remember(message, width, style, context) {
                    // The dots of a shortened title stand for the full stop after it too.
                    val sentence = { title: String -> context.getString(message.sentence, title).replace("….", "…") }
                    val lines = { title: String ->
                        measurer.measure(
                            text = sentence(title),
                            style = style,
                            constraints = Constraints(maxWidth = width),
                        ).lineCount
                    }
                    sentence(shorten(message.title, lines))
                }
                val whole = stringResource(message.sentence, message.title)
                Text(
                    text = shown,
                    style = style,
                    color = colors.textPrimary,
                    minLines = 2,
                    modifier = Modifier.semantics {
                        contentDescription = whole
                        liveRegion = LiveRegionMode.Polite
                    },
                )
            }
            LinkBesideUndo(
                link = {
                    // Around one line 15 makes 48, and it leaves as much under the letters as beside them.
                    if (open != null) Box(
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .clickable(role = Role.Button, onClick = open)
                            .padding(start = 16.dp, end = 4.dp, top = 15.dp, bottom = 15.dp),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        WordsWithArrow(stringResource(R.string.undo_one_star_link))
                    }
                },
                undo = undo,
            )
        }
    }
}

/**
 * What a sheet shows while one star waits. The notice lies over its lower end, as it does on the
 * page below, so that Undo stays in reach. Without [linked] the setting is what the sheet shows.
 */
@Composable
internal fun SheetUnderOneStarNotice(
    notice: UndoNotice?,
    onUndo: (key: String) -> Unit,
    linked: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.BottomCenter) {
        SheetContent(content = content)
        val open = LocalOpenOneStarDeletion.current
        CompositionLocalProvider(LocalOpenOneStarDeletion provides open.takeIf { linked }) {
            UndoNoticeBar(
                undoNotice = notice,
                onUndo = onUndo,
                modifier = Modifier
                    .navigationBarsPadding()
                    .windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal))
                    .padding(16.dp),
            )
        }
    }
}

/** The arrow stands after the last word, on whichever line that is. */
@Composable
private fun WordsWithArrow(words: String) {
    val color = LocalSoulbeetColors.current.textSecondary
    val arrow = rememberVectorPainter(Icons.Filled.ChevronRight)
    var laidOut by remember { mutableStateOf<TextLayoutResult?>(null) }
    Text(
        text = words,
        style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold),
        color = color,
        onTextLayout = { laidOut = it },
        modifier = Modifier
            .drawBehind {
                val text = laidOut ?: return@drawBehind
                val last = text.lineCount - 1
                val size = 16.dp.toPx()
                val top = (text.getLineTop(last) + text.getLineBottom(last) - size) / 2
                translate(text.getLineRight(last) + 4.dp.toPx(), top) {
                    with(arrow) { draw(Size(size, size), colorFilter = ColorFilter.tint(color)) }
                }
            }
            .padding(end = 20.dp),
    )
}

/** Undo gets a line of its own where the longest word of the link does not fit beside it. */
@Composable
private fun LinkBesideUndo(link: @Composable () -> Unit, undo: @Composable () -> Unit) {
    Layout(
        content = {
            Box { link() }
            Box { undo() }
        },
        modifier = Modifier.fillMaxWidth(),
    ) { (words, button), constraints ->
        val width = constraints.maxWidth
        val free = constraints.copy(minWidth = 0, minHeight = 0)
        val right = button.measure(free)
        val beside = (width - right.width).coerceAtLeast(0)
        val stacked = words.minIntrinsicWidth(Constraints.Infinity) > beside
        val left = words.measure(free.copy(maxWidth = if (stacked) width else beside))
        val height = maxOf(left.height, right.height)
        layout(width, if (stacked) left.height + right.height else height) {
            left.placeRelative(0, if (stacked) 0 else (height - left.height) / 2)
            right.placeRelative(width - right.width, if (stacked) left.height else (height - right.height) / 2)
        }
    }
}

/** Fewer letters than this do not tell which song it is. */
private const val ENOUGH_LETTERS = 12

/** The longest beginning of [title] with which the sentence keeps to two lines, or to three where little is left. */
internal fun shorten(title: String, lines: (String) -> Int): String {
    val room = maxOf(2, lines("…"))
    val short = shorten(title, room, lines)
    return if (short == title || short.length > ENOUGH_LETTERS) short else shorten(title, room + 1, lines)
}

private fun shorten(title: String, room: Int, lines: (String) -> Int): String {
    if (lines(title) <= room) return title
    var fits = 0
    var tooLong = title.length
    while (tooLong - fits > 1) {
        val middle = (fits + tooLong) / 2
        if (lines(title.beginning(middle)) <= room) fits = middle else tooLong = middle
    }
    return title.beginning(fits)
}

private fun String.beginning(length: Int): String {
    val end = if (length > 0 && this[length - 1].isHighSurrogate()) length - 1 else length
    return take(end).trimEnd() + "…"
}
