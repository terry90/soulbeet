package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.requestFocusIfPresent

/** The height of what is said and listed, which grows with the text size. */
private val BodyHeight = 232.sp

/** Less than two files in sight is too little to decide by. */
private val LeastBodyHeight = 96.sp

/** One of each plural form, the last as wide as a number gets. */
private val Counts = listOf(1, 2, 5, 999)

/**
 * Shows exactly what a discard would delete. Nothing goes before its listener says so.
 *
 * It has one size in every state, so that the red button never comes up under a finger that is
 * about to press another.
 */
@Composable
fun DiscardReviewDialog(
    review: DiscardReviewUiState,
    /** The list is not up to date, so nothing is deleted from it. */
    isHeld: Boolean,
    onCheckAgain: () -> Unit,
    onConfirm: () -> Unit,
    onClose: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val keep = remember { FocusRequester() }
    val step = review.step
    val deleting = step is DiscardStep.Deleting
    val files = when (step) {
        is DiscardStep.Review -> step.files
        is DiscardStep.Deleting -> step.files
        else -> null
    }
    val none = stringResource(R.string.downloads_discard_none_title, review.title)
    val heading = stringResource(R.string.downloads_discard_heading)
    val titleOf = @Composable { count: Int ->
        pluralStringResource(R.plurals.downloads_discard_title, count, count, review.title)
    }
    val leftOf = @Composable { count: Int ->
        pluralStringResource(R.plurals.downloads_discard_left_title, count, count)
    }
    val headings = listOf(heading, none) + Counts.map { titleOf(it) } + Counts.map { leftOf(it) }
    val headingStyle = type.titleMd.copy(color = colors.textPrimary)
    // The tap that opened this, and the one that deleted, can be a double one.
    val foot = remember { PressPlace() }
    LaunchedEffect(step.isOver) { foot.press() }

    AlertDialog(
        onDismissRequest = onClose,
        containerColor = colors.surfaceHigh,
        text = {
            HeadingAndBody(
                headings = headings,
                style = headingStyle,
                heading = {
                    ChangingWords(
                        words = headings,
                        showing = when {
                            files != null && files.isEmpty() -> none
                            files != null -> titleOf(files.size)
                            step is DiscardStep.Left -> leftOf(step.files.size)
                            else -> heading
                        },
                        style = headingStyle,
                        contentAlignment = Alignment.TopStart,
                    )
                },
            ) {
                Line(
                    when (step) {
                        DiscardStep.Checking -> stringResource(R.string.downloads_discard_checking)
                        is DiscardStep.Review, is DiscardStep.Deleting -> stringResource(
                            if (files.isNullOrEmpty()) {
                                R.string.downloads_discard_none_hint
                            } else {
                                R.string.downloads_discard_hint
                            },
                        )
                        is DiscardStep.Left ->
                            pluralStringResource(R.plurals.downloads_discard_left_hint, step.deleted, step.deleted)
                        DiscardStep.Changed -> stringResource(R.string.downloads_discard_changed)
                        DiscardStep.Gone -> stringResource(R.string.downloads_discard_gone)
                        DiscardStep.Unsupported -> stringResource(R.string.downloads_discard_unsupported)
                        DiscardStep.Unconfirmed -> stringResource(R.string.downloads_discard_unconfirmed)
                        is DiscardStep.Refused -> stringResource(
                            if (step.unreachable) R.string.errors_server_unreachable else R.string.errors_try_again,
                        )
                    },
                    colors.textSecondary,
                )
                // Not beside "Keep files": the red button comes up there.
                if (step.canCheckAgain) {
                    OutlinedButton(
                        onClick = {
                            foot.press()
                            if (isHeld) return@OutlinedButton
                            keep.requestFocusIfPresent()
                            onCheckAgain()
                        },
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.5f)),
                        contentPadding = ButtonPadding,
                        modifier = Modifier.heightIn(min = 48.dp).heldBack(isHeld),
                    ) { Label(stringResource(R.string.downloads_discard_check_again), colors.accentText) }
                }
                val named = if (step is DiscardStep.Left) step.files else files.orEmpty()
                if (named.isNotEmpty()) {
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.sm,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column {
                            named.forEachIndexed { nth, name ->
                                if (nth > 0) HorizontalDivider(color = colors.borderSubtle)
                                Text(
                                    text = name,
                                    style = type.bodySm,
                                    color = colors.textPrimary,
                                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                                )
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            val keepFiles = stringResource(R.string.downloads_discard_keep)
            val close = stringResource(R.string.android_common_close)
            val stop = stringResource(R.string.downloads_discard_none_confirm)
            val confirmOf = @Composable { count: Int ->
                pluralStringResource(R.plurals.downloads_discard_confirm, count, count)
            }
            Buttons(
                first = listOf(keepFiles, close),
                second = listOf(stop) + Counts.map { confirmOf(it) },
                hasSecond = !step.isOver,
                style = type.body.copy(fontWeight = FontWeight.SemiBold),
            ) { isFirst, words, width ->
                if (isFirst) {
                    CloseButton(
                        label = when (step) {
                            DiscardStep.Checking, DiscardStep.Changed -> keepFiles
                            else -> if (files != null) keepFiles else close
                        },
                        onClick = { if (!step.isOver || foot.press()) onClose() },
                        modifier = width.focusRequester(keep),
                        enabled = !deleting,
                        words = words,
                    )
                    LaunchedEffect(deleting) { if (!deleting) keep.requestFocusIfPresent() }
                } else {
                    Box(width) {
                        Room(words)
                        if (files != null) {
                            SeriousButton(
                                label = if (files.isEmpty()) stop else confirmOf(files.size),
                                onClick = { if (foot.press() && !isHeld) onConfirm() },
                                modifier = Modifier.matchParentSize().heldBack(isHeld),
                                isBusy = deleting,
                            )
                        }
                    }
                }
            }
        },
    )
}

@Composable
internal fun CloseButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier,
    enabled: Boolean = true,
    /** What else it can say, which it has room for. */
    words: List<String> = emptyList(),
) {
    val colors = LocalSoulbeetColors.current
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, colors.borderDefault),
        contentPadding = ButtonPadding,
        modifier = modifier.heightIn(min = 48.dp),
    ) { Label(label, if (enabled) colors.textPrimary else colors.textMuted, words) }
}

/** Asked for in a question. While it works, it cannot be pressed again. */
@Composable
internal fun SeriousButton(label: String, onClick: () -> Unit, modifier: Modifier, isBusy: Boolean = false) {
    val colors = LocalSoulbeetColors.current
    Button(
        onClick = onClick,
        enabled = !isBusy,
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = colors.crimsonSolid,
            contentColor = Color.White,
        ),
        contentPadding = ButtonPadding,
        modifier = modifier.heightIn(min = 48.dp),
    ) {
        if (isBusy) {
            CircularProgressIndicator(
                color = colors.textMuted,
                strokeWidth = 2.dp,
                modifier = Modifier.size(18.dp),
            )
        } else {
            Label(label, Color.White)
        }
    }
}

@Composable
private fun Line(text: String, color: Color) {
    Text(text = text, style = LocalSoulbeetTypography.current.bodySm, color = color)
}

private val ButtonPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp)

@Composable
private fun Label(text: String, color: Color, words: List<String> = emptyList()) {
    ChangingWords(
        words = words,
        showing = text,
        style = LocalSoulbeetTypography.current.body.copy(
            fontWeight = FontWeight.SemiBold,
            color = color,
            textAlign = TextAlign.Center,
        ),
    )
}

/** The heading over what scrolls. Where that leaves too little to read, both scroll together. */
@Composable
private fun HeadingAndBody(
    headings: List<String>,
    style: TextStyle,
    heading: @Composable () -> Unit,
    body: @Composable ColumnScope.() -> Unit,
) {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val (height, least) = with(density) { BodyHeight.toDp() to LeastBodyHeight.toDp() }
    BoxWithConstraints {
        val headingHeight = with(density) {
            val width = Constraints(maxWidth = constraints.maxWidth)
            headings.maxOf { measurer.measure(it, style, constraints = width).size.height }.toDp() + HeadingGap
        }
        val scrolls = Modifier.verticalScroll(rememberScrollState())
        val together = maxHeight - headingHeight < least
        Column(if (together) Modifier.height(headingHeight + height).then(scrolls) else Modifier) {
            Box(Modifier.padding(bottom = HeadingGap)) { heading() }
            Column(
                modifier = (if (together) Modifier else Modifier.height(height).then(scrolls))
                    .semantics { liveRegion = LiveRegionMode.Polite },
                verticalArrangement = Arrangement.spacedBy(12.dp),
                content = body,
            )
        }
    }
}

private val HeadingGap = 16.dp

/**
 * Side by side where the longest words of both fit on their line, else the first above the second.
 * Both have their room from the start. While there is no second, the first is as wide as both, on the last line.
 */
@Composable
internal fun Buttons(
    first: List<String>,
    second: List<String>,
    hasSecond: Boolean,
    style: TextStyle,
    button: @Composable (isFirst: Boolean, words: List<String>, width: Modifier) -> Unit,
) {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val needs = { words: List<String> ->
        with(density) { words.maxOf { measurer.measure(it, style, softWrap = false).size.width }.toDp() } + 36.dp
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        if (needs(first) + needs(second) + 10.dp <= maxWidth) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                button(true, first, Modifier.weight(needs(first).value))
                if (hasSecond) button(false, second, Modifier.weight(needs(second).value))
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (!hasSecond) Room(second)
                button(true, first, Modifier.fillMaxWidth())
                if (hasSecond) button(false, second, Modifier.fillMaxWidth())
            }
        }
    }
}

/** As high as a button with the longest of [words]. */
@Composable
private fun Room(words: List<String>) {
    Box(Modifier.heightIn(min = 48.dp).padding(ButtonPadding)) { Label("", Color.White, words) }
}
