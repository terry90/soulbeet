package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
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
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.requestFocusIfPresent

/** Shows exactly what a discard would delete. Nothing goes before its listener says so. */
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

    AlertDialog(
        onDismissRequest = onClose,
        containerColor = colors.surfaceHigh,
        title = {
            Text(
                text = when {
                    files != null && files.isEmpty() ->
                        stringResource(R.string.downloads_discard_none_title, review.title)
                    files != null ->
                        pluralStringResource(R.plurals.downloads_discard_title, files.size, files.size, review.title)
                    step is DiscardStep.Left ->
                        pluralStringResource(R.plurals.downloads_discard_left_title, step.files.size, step.files.size)
                    else -> stringResource(R.string.downloads_discard_heading)
                },
                style = type.titleMd,
                color = colors.textPrimary,
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .verticalScroll(rememberScrollState())
                    .semantics { liveRegion = LiveRegionMode.Polite },
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (step is DiscardStep.Review && step.changed) {
                    Line(stringResource(R.string.downloads_discard_changed), colors.gold)
                }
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
                        DiscardStep.Gone -> stringResource(R.string.downloads_discard_gone)
                        DiscardStep.Unsupported -> stringResource(R.string.downloads_discard_unsupported)
                        DiscardStep.Unconfirmed -> stringResource(R.string.downloads_discard_unconfirmed)
                        is DiscardStep.Refused -> stringResource(
                            if (step.unreachable) R.string.errors_server_unreachable else R.string.errors_try_again,
                        )
                    },
                    colors.textSecondary,
                )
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
            val closing = stringResource(
                if (files != null || step == DiscardStep.Checking) {
                    R.string.downloads_discard_keep
                } else {
                    R.string.android_common_close
                },
            )
            val other = when {
                files != null && files.isEmpty() -> stringResource(R.string.downloads_discard_none_confirm)
                files != null -> pluralStringResource(R.plurals.downloads_discard_confirm, files.size, files.size)
                step is DiscardStep.Unconfirmed || step is DiscardStep.Refused ->
                    stringResource(R.string.downloads_discard_check_again)
                else -> null
            }
            Buttons(
                first = closing,
                second = other,
                style = type.body.copy(fontWeight = FontWeight.SemiBold),
            ) { isFirst, label, width ->
                when {
                    isFirst -> {
                        CloseButton(label, onClose, width.focusRequester(keep), enabled = !deleting)
                        LaunchedEffect(deleting) { if (!deleting) keep.requestFocusIfPresent() }
                    }
                    files != null -> Button(
                        onClick = { if (!isHeld) onConfirm() },
                        enabled = !deleting,
                        shape = SoulbeetShapes.full,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = colors.crimsonSolid,
                            contentColor = Color.White,
                        ),
                        contentPadding = ButtonPadding,
                        modifier = width.heightIn(min = 48.dp).heldBack(isHeld),
                    ) {
                        if (deleting) {
                            CircularProgressIndicator(
                                color = colors.textMuted,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp),
                            )
                        } else {
                            Label(label, Color.White)
                        }
                    }
                    else -> OutlinedButton(
                        onClick = { if (!isHeld) onCheckAgain() },
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.5f)),
                        contentPadding = ButtonPadding,
                        modifier = width.heightIn(min = 48.dp).heldBack(isHeld),
                    ) { Label(label, colors.accentText) }
                }
            }
        },
    )
}

@Composable
internal fun CloseButton(label: String, onClick: () -> Unit, modifier: Modifier, enabled: Boolean = true) {
    val colors = LocalSoulbeetColors.current
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, colors.borderDefault),
        contentPadding = ButtonPadding,
        modifier = modifier.heightIn(min = 48.dp),
    ) { Label(label, if (enabled) colors.textPrimary else colors.textMuted) }
}

@Composable
private fun Line(text: String, color: Color) {
    Text(text = text, style = LocalSoulbeetTypography.current.bodySm, color = color)
}

private val ButtonPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp)

@Composable
private fun Label(text: String, color: Color) {
    Text(
        text = text,
        style = LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold),
        color = color,
        textAlign = TextAlign.Center,
    )
}

/** Side by side where both labels fit on their line, else the first above the second. */
@Composable
private fun Buttons(
    first: String,
    second: String?,
    style: TextStyle,
    button: @Composable (isFirst: Boolean, label: String, width: Modifier) -> Unit,
) {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val needs = { label: String ->
        with(density) { measurer.measure(label, style, softWrap = false).size.width.toDp() } + 36.dp
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        when {
            second == null -> button(true, first, Modifier.fillMaxWidth())
            needs(first) + needs(second) + 10.dp <= maxWidth -> Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                button(true, first, Modifier.weight(needs(first).value))
                button(false, second, Modifier.weight(needs(second).value))
            }
            else -> Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                button(true, first, Modifier.fillMaxWidth())
                button(false, second, Modifier.fillMaxWidth())
            }
        }
    }
}
