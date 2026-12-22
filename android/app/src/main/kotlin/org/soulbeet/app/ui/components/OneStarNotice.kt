package org.soulbeet.app.ui.components

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.UndoMessage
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
    Column {
        BoxWithConstraints(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 12.dp)) {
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
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(end = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (open == null) {
                Spacer(Modifier)
            } else {
                Row(
                    modifier = Modifier
                        .weight(1f, fill = false)
                        .heightIn(min = 48.dp)
                        .clickable(role = Role.Button, onClick = open)
                        .padding(start = 16.dp, end = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.undo_one_star_link),
                        style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textSecondary,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    Icon(Icons.Filled.ChevronRight, null, Modifier.size(16.dp), tint = colors.textSecondary)
                }
            }
            undo()
        }
    }
}

/** The longest beginning of [title] with which the sentence keeps to two lines. */
internal fun shorten(title: String, lines: (String) -> Int): String {
    if (lines(title) <= 2) return title
    val room = maxOf(2, lines("…"))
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
