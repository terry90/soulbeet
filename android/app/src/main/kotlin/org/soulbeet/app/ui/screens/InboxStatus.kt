package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.soulbeet.app.InboxHeader
import org.soulbeet.app.InboxTrouble
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.requestFocusIfPresent

private val Gap = 12.dp
private val PillMargin = 14.dp

/** How much of a failure has room. Each takes less than the one before. */
private enum class Room {
    LINE,
    TWO_LINES,

    /** Retry is a circle with its arrow. */
    CIRCLE,

    /** The words are only a sign. */
    SIGN,
}

@StringRes
private fun words(trouble: InboxTrouble): Int = when (trouble) {
    InboxTrouble.READ_ALL -> R.string.notifications_mark_all_failed
    InboxTrouble.READ -> R.string.notifications_mark_failed
    InboxTrouble.DISMISS -> R.string.notifications_dismiss_failed
    InboxTrouble.LIST -> R.string.notifications_refresh_failed
}

/** What stands between the title of the list and its cross. Neither of them ever moves for it. */
@Composable
internal fun InboxStatus(
    header: InboxHeader,
    onMarkAllRead: () -> Unit,
    onRetry: () -> Unit,
    /** Takes the keyboard focus once the command is gone. */
    thenFocus: FocusRequester,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val place = remember { PressPlace() }
    val trouble = (header as? InboxHeader.Failed)?.trouble
    val marking = header == InboxHeader.Marking
    val gone = header == InboxHeader.Quiet
    val failure = trouble?.let { stringResource(words(it)) }
    val retry = stringResource(R.string.android_common_retry)
    val mark = stringResource(R.string.notifications_mark_all_read)
    val busy = stringResource(R.string.notifications_marking)
    val name = when {
        trouble != null -> retry
        marking -> busy
        else -> mark
    }

    var isFocused by remember { mutableStateOf(false) }
    var wasMarking by remember { mutableStateOf(false) }
    var isMarked by remember { mutableStateOf(false) }
    LaunchedEffect(header) {
        isMarked = wasMarking && (gone || header == InboxHeader.Unread)
        wasMarking = marking
        if (gone && isFocused) thenFocus.requestFocusIfPresent()
    }
    val spoken = failure ?: if (isMarked) stringResource(R.string.notifications_marked) else ""

    BoxWithConstraints(modifier.height(48.dp), contentAlignment = Alignment.CenterEnd) {
        Box(
            Modifier.size(1.dp).semantics {
                liveRegion = LiveRegionMode.Polite
                if (spoken.isNotEmpty()) contentDescription = spoken
            },
        )
        val style = type.bodySm.copy(fontWeight = FontWeight.SemiBold)
        val hasWords = listOf(mark, busy).all { linesFor(it, style, maxWidth - 26.dp) == 1 }
        val room = failure?.let { roomFor(it, retry, maxWidth) }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Gap)) {
            if (failure != null) {
                if (room == Room.SIGN) {
                    Named(failure) {
                        Icon(
                            Icons.Outlined.WarningAmber,
                            contentDescription = null,
                            tint = colors.gold,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                } else {
                    Text(
                        text = failure,
                        style = type.bodySm,
                        color = colors.gold,
                        textAlign = TextAlign.End,
                        modifier = Modifier.weight(1f, fill = false).clearAndSetSemantics {},
                    )
                }
            }
            val shown by animateFloatAsState(if (gone) 0f else 1f, label = "command")
            // One target for all it can say, so it keeps the focus.
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .heightIn(min = 48.dp)
                    .widthIn(min = if (trouble == null) 48.dp else 32.dp)
                    .alpha(shown)
                    .onFocusChanged { isFocused = it.isFocused }
                    .then(
                        if (gone) {
                            Modifier.clearAndSetSemantics {}
                        } else {
                            Modifier.clickable {
                                if (!place.press() || marking) return@clickable
                                if (trouble != null) onRetry() else onMarkAllRead()
                            }
                        },
                    )
                    .semantics(mergeDescendants = true) {
                        role = Role.Button
                        contentDescription = name
                        if (marking) disabled()
                    },
            ) {
                CompositionLocalProvider(
                    LocalContentColor provides if (trouble == null) colors.textSecondary else colors.textPrimary,
                ) {
                    val round = Modifier
                        .clip(SoulbeetShapes.full)
                        .background(colors.surfaceHigh)
                        .border(1.dp, colors.borderDefault, SoulbeetShapes.full)
                    when {
                        trouble == null && hasWords -> ChangingWords(
                            words = listOf(mark),
                            showing = if (marking) busy else mark,
                            working = busy,
                            style = style,
                            icon = Icons.Filled.Check,
                            contentAlignment = Alignment.CenterEnd,
                            modifier = Modifier.clearAndSetSemantics {},
                        )
                        marking -> CircularProgressIndicator(
                            color = LocalContentColor.current,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(18.dp),
                        )
                        trouble == null -> Named(mark) { Icon(Icons.Filled.Check, null, Modifier.size(18.dp)) }
                        room == Room.LINE || room == Room.TWO_LINES -> Box(
                            round.height(32.dp).padding(horizontal = PillMargin),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(retry, style = style, modifier = Modifier.clearAndSetSemantics {})
                        }
                        else -> Box(round.size(32.dp), contentAlignment = Alignment.Center) {
                            Icon(Icons.Filled.Refresh, contentDescription = null, Modifier.size(18.dp))
                        }
                    }
                }
            }
        }
    }
}

/** A sign without words says them when it is held. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Named(name: String, sign: @Composable () -> Unit) {
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(name) } },
        state = rememberTooltipState(),
        content = sign,
    )
}

@Composable
private fun roomFor(failure: String, retry: String, width: Dp): Room {
    val type = LocalSoulbeetTypography.current
    val density = LocalDensity.current
    val measured = rememberTextMeasurer().measure(retry, type.bodySm.copy(fontWeight = FontWeight.SemiBold))
    val pill = with(density) { measured.size.width.toDp() } + PillMargin * 2
    val besidePill = linesFor(failure, type.bodySm, width - Gap - pill)
    return when {
        besidePill == 1 -> Room.LINE
        besidePill == 2 -> Room.TWO_LINES
        linesFor(failure, type.bodySm, width - Gap - 32.dp) == 2 -> Room.CIRCLE
        else -> Room.SIGN
    }
}

/** How many lines [text] takes in [width], or null when one of its words does not fit. */
@Composable
internal fun linesFor(text: String, style: TextStyle, width: Dp): Int? {
    val room = with(LocalDensity.current) { width.roundToPx() }
    if (room <= 0) return null
    val laid = rememberTextMeasurer().measure(text, style, constraints = Constraints(maxWidth = room))
    return laid.lineCount.takeIf { laid.multiParagraph.intrinsics.minIntrinsicWidth <= room }
}
