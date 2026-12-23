package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import org.soulbeet.app.R
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.PagePresses
import org.soulbeet.app.ui.components.rememberDeletionPress
import org.soulbeet.app.ui.components.requestFocusIfPresent

/** The tint reaches further out than the text, which stays on the line of the page. */
private val TintBeyondText = 12.dp

/**
 * The red switch that lets a rating sync delete the songs the listener rates one star. The warning
 * is always there, on and off, and only the line of the title can be pressed.
 */
@Composable
internal fun OneStarSetting(
    ui: OneStarUi,
    offline: Boolean,
    presses: PagePresses,
    onChange: (Boolean) -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
    highlight: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val known = ui.enabled
    val focus = remember { FocusRequester() }
    // The link of the notice can lead here from this page too, or back to it. Then both start anew.
    // Turning the phone does not bring the focus back here.
    var focused by key(highlight) { rememberSaveable { mutableStateOf(false) } }
    // The frame has done its work with the first press, or once the focus has moved on.
    var marked by key(highlight) { rememberSaveable { mutableStateOf(highlight) } }
    var hadFocus by remember { mutableStateOf(false) }
    // The press on that link came before.
    val before = remember(highlight) { presses.count }
    LaunchedEffect(presses.count) { if (presses.count != before) marked = false }
    // A sheet that is still opening has no focus to give.
    val ready = marked && known != null && LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(ready) {
        if (ready && !focused) focused = focus.requestFocusIfPresent()
    }
    val press = rememberDeletionPress(presses, turnsOn = known?.not())
    Column(
        modifier = modifier
            .beyondText(TintBeyondText)
            .drawBehind {
                if (!marked) return@drawBehind
                val gap = 4.dp.toPx()
                drawRoundRect(
                    color = colors.textPrimary,
                    topLeft = Offset(-gap, -gap),
                    size = Size(size.width + 2 * gap, size.height + 2 * gap),
                    cornerRadius = CornerRadius(TintBeyondText.toPx() + gap),
                    style = Stroke(2.dp.toPx()),
                )
            }
            .background(colors.crimsonSurface, SoulbeetShapes.md)
            .border(1.dp, colors.crimsonSolid, SoulbeetShapes.md)
            .padding(TintBeyondText),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        SettingsToggle(
            title = stringResource(R.string.settings_sharing_auto_delete_title),
            subtitle = null,
            checked = known,
            onCheckedChange = { if (press.counts(turnsOn = it)) onChange(it) },
            modifier = press.modifier.focusRequester(focus).onFocusChanged {
                if (hadFocus && !it.isFocused) marked = false
                hadFocus = it.isFocused
            },
            enabled = !offline,
            danger = true,
            wordsBelow = true,
        )
        SettingsDetail(stringResource(R.string.settings_sharing_auto_delete_desc))
        InPlaceOf(
            sentence = stringResource(R.string.settings_sharing_auto_delete_protected),
            status = when {
                offline -> ({ SettingsDetail(stringResource(R.string.settings_desktop_shares_offline_hint)) })
                ui.saving -> ({ SettingStatus(saving = true) })
                ui.refused != null -> ({
                    val asked = ui.refused.asked
                    val again = rememberDeletionPress(presses, turnsOn = asked)
                    SettingStatus(
                        problem = stringResource(R.string.settings_common_not_saved),
                        reason = ui.refused.why.message(),
                        retryModifier = again.modifier,
                    ) {
                        if (again.counts(turnsOn = asked)) onChange(asked)
                    }
                })
                known == null && ui.loading -> ({
                    SettingsDetail(stringResource(R.string.dashboard_one_star_checking))
                })
                known == null -> ({
                    SettingStatus(stringResource(R.string.dashboard_one_star_unknown), onRetry = onRetry)
                })
                else -> null
            },
        )
    }
}

/** What is said about the car button. As high as the longer text, so that no choice moves the page. */
@Composable
internal fun CarButtonWords(oneStar: Boolean) {
    Box(Modifier.fillMaxWidth()) {
        Box(Modifier.shownIf(oneStar)) { CarOneStarWarning() }
        Box(Modifier.shownIf(!oneStar).padding(top = 4.dp)) {
            SettingsDetail(stringResource(R.string.android_settings_auto_controls_sub))
        }
    }
}

/** Keeps its room when it is not shown. It is not placed then, so it takes no press and nobody hears of it. */
internal fun Modifier.shownIf(shown: Boolean): Modifier =
    if (shown) zIndex(1f) else keepsRoomOnly().clearAndSetSemantics {}

private fun Modifier.keepsRoomOnly(): Modifier = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints)
    layout(placeable.width, placeable.height) {}
}

@Composable
private fun CarOneStarWarning() {
    val colors = LocalSoulbeetColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.crimsonSurface, SoulbeetShapes.md)
            .border(1.dp, colors.crimsonSolid, SoulbeetShapes.md)
            .padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(
            imageVector = Icons.Outlined.WarningAmber,
            contentDescription = null,
            tint = colors.crimsonText,
            modifier = Modifier.size(20.dp),
        )
        Text(
            text = stringResource(R.string.android_settings_auto_one_star_warning) + " " +
                stringResource(R.string.android_settings_auto_drop_warning),
            style = LocalSoulbeetTypography.current.bodySm,
            color = colors.textPrimary,
        )
    }
}

/**
 * What became of a changed setting, with short words for the [problem] and why there is one. Retry
 * gets a line of its own where the longest word does not fit beside it. A [reason] that needs more
 * room than there is keeps its first sentence.
 */
@Composable
internal fun SettingStatus(
    problem: String = "",
    reason: String = "",
    saving: Boolean = false,
    retryModifier: Modifier = Modifier,
    onRetry: (() -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    if (saving) {
        StatusLine(AnnotatedString(stringResource(R.string.android_settings_saving))) {
            CircularProgressIndicator(Modifier.size(StatusIcon), color = colors.textSecondary, strokeWidth = 2.dp)
        }
        return
    }
    val texts = listOf(reason, reason.substringBefore(". ") + ".", "").map { why ->
        buildAnnotatedString {
            withStyle(SpanStyle(color = colors.crimsonText)) { append(problem) }
            if (reason.isNotEmpty() && why.isNotEmpty()) append(if (problem.isEmpty()) why else " $why")
        }
    }.distinct().filter { it.isNotEmpty() }
    val icon = @Composable { Icon(Icons.Outlined.ErrorOutline, null, Modifier.size(StatusIcon), tint = colors.crimsonText) }
    if (onRetry == null) {
        StatusLine(texts.first(), icon = icon)
        return
    }
    val again = stringResource(R.string.android_common_retry)
    val bold = style.copy(fontWeight = FontWeight.SemiBold)
    BoxWithConstraints {
        val measurer = rememberTextMeasurer()
        val density = LocalDensity.current
        val way = remember(texts, again, constraints, density, style) {
            density.statusWay(measurer, texts, again, style, bold, constraints)
        }
        val retry = @Composable { RetryButton(onRetry, retryModifier) }
        // What is higher than its room lies over the middle of it.
        Column(Modifier.wrapContentHeight(unbounded = true), verticalArrangement = Arrangement.spacedBy(AboveRetry)) {
            StatusLine(way.words, icon = icon, retry = retry.takeIf { way.beside })
            if (!way.beside) Box(Modifier.padding(start = StatusIcon + StatusGap)) { retry() }
        }
    }
}

/** 32 high for the eye. The finger still gets 48. */
@Composable
internal fun RetryButton(onClick: () -> Unit, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
        OutlinedButton(
            onClick = onClick,
            shape = SoulbeetShapes.full,
            border = BorderStroke(1.dp, colors.borderDefault),
            contentPadding = PaddingValues(horizontal = RetrySides),
            modifier = modifier.heightIn(min = RetryHeight),
        ) {
            Text(
                text = stringResource(R.string.android_common_retry),
                style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold),
                color = colors.textPrimary,
            )
        }
    }
}

private val StatusIcon = 16.dp
private val StatusGap = 8.dp
private val RetryHeight = 32.dp
private val RetrySides = 12.dp
private val AboveRetry = 4.dp

/** One way to show a status with Retry, which stands [beside] the words or under them. */
private class StatusWay(val words: AnnotatedString, val beside: Boolean, val height: Int)

/** The first of [texts] that fits into [room]. No word is broken for the button beside it. */
private fun Density.statusWay(
    measurer: TextMeasurer,
    texts: List<AnnotatedString>,
    again: String,
    style: TextStyle,
    bold: TextStyle,
    room: Constraints,
): StatusWay {
    val retry = measurer.measure(again, bold).size
    val button = maxOf(retry.height, RetryHeight.roundToPx())
    val whole = room.maxWidth - (StatusIcon + StatusGap).roundToPx()
    val part = whole - retry.width - (RetrySides * 2 + StatusGap).roundToPx()
    val high = { words: AnnotatedString, width: Int ->
        measurer.measure(words, style, constraints = Constraints(maxWidth = width.coerceAtLeast(0))).size.height
    }
    val ways = texts.map { words ->
        val under = StatusWay(words, beside = false, high(words, whole) + AboveRetry.roundToPx() + button)
        if (measurer.measure(words, style).multiParagraph.minIntrinsicWidth > part) listOf(under)
        else listOf(StatusWay(words, beside = true, maxOf(high(words, part), button)), under)
    }
    // A sentence of one line is lower than the button.
    return ways.flatten().firstOrNull { it.height <= maxOf(room.maxHeight, button) } ?: ways.last().minBy { it.height }
}

@Composable
private fun StatusLine(words: AnnotatedString, retry: (@Composable () -> Unit)? = null, icon: @Composable () -> Unit) {
    val style = LocalSoulbeetTypography.current.bodySm
    Row(
        horizontalArrangement = Arrangement.spacedBy(StatusGap),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(Modifier.weight(1f, fill = false), horizontalArrangement = Arrangement.spacedBy(StatusGap)) {
            // In the middle of the first line.
            Box(Modifier.height(with(LocalDensity.current) { style.lineHeight.toDp() }), Alignment.Center) { icon() }
            Text(
                text = words,
                style = style,
                color = LocalSoulbeetColors.current.textSecondary,
                modifier = Modifier.weight(1f, fill = false).semantics { liveRegion = LiveRegionMode.Polite },
            )
        }
        retry?.invoke()
    }
}

/** [status] lies where [sentence] was, which keeps its room: nothing moves when it comes or goes. */
@Composable
internal fun InPlaceOf(
    sentence: String,
    status: (@Composable () -> Unit)?,
    /** How far the words may reach under the sentence, where the caller leaves them that room. */
    below: Dp = 0.dp,
) {
    Layout(
        content = {
            Box(Modifier.shownIf(status == null)) { SettingsDetail(sentence) }
            Box { status?.invoke() }
        },
        modifier = Modifier.fillMaxWidth(),
    ) { (still, above), constraints ->
        val free = constraints.copy(minWidth = 0, minHeight = 0)
        val room = still.measure(free)
        val shown = above.measure(free.copy(maxHeight = room.height + below.roundToPx()))
        layout(constraints.maxWidth, room.height) {
            room.placeRelative(0, 0)
            shown.placeRelative(0, 0)
        }
    }
}

private fun Modifier.beyondText(by: Dp): Modifier = layout { measurable, constraints ->
    val side = by.roundToPx()
    val placeable = measurable.measure(
        constraints.copy(
            minWidth = constraints.minWidth + 2 * side,
            maxWidth = constraints.maxWidth + 2 * side,
        ),
    )
    layout(placeable.width - 2 * side, placeable.height) { placeable.place(-side, 0) }
}
