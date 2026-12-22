package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

/** Shows exactly what a discard would delete. Nothing goes before its listener says so. */
@Composable
fun DiscardReviewDialog(
    review: DiscardReviewUiState,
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
                (if (step is DiscardStep.Left) step.files else files.orEmpty()).forEach { name ->
                    Line(name, colors.textPrimary)
                }
            }
        },
        confirmButton = {
            when {
                files != null -> Button(
                    onClick = onConfirm,
                    enabled = !deleting,
                    shape = SoulbeetShapes.full,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.crimsonSolid,
                        contentColor = Color.White,
                    ),
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    if (deleting) {
                        CircularProgressIndicator(
                            color = colors.textMuted,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(18.dp),
                        )
                    } else {
                        Text(
                            text = if (files.isEmpty()) {
                                stringResource(R.string.downloads_discard_none_confirm)
                            } else {
                                pluralStringResource(R.plurals.downloads_discard_confirm, files.size, files.size)
                            },
                            style = type.body,
                        )
                    }
                }
                step is DiscardStep.Unconfirmed || step is DiscardStep.Refused -> OutlinedButton(
                    onClick = onCheckAgain,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.5f)),
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text(
                        text = stringResource(R.string.downloads_discard_check_again),
                        style = type.body,
                        color = colors.accentText,
                    )
                }
            }
        },
        dismissButton = {
            LaunchedEffect(deleting) { if (!deleting) keep.requestFocus() }
            OutlinedButton(
                onClick = onClose,
                enabled = !deleting,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.borderDefault),
                modifier = Modifier
                    .heightIn(min = 48.dp)
                    .focusRequester(keep),
            ) {
                Text(
                    text = stringResource(
                        if (files != null || step == DiscardStep.Checking) {
                            R.string.downloads_discard_keep
                        } else {
                            R.string.android_common_close
                        },
                    ),
                    style = type.body,
                    color = colors.textPrimary,
                )
            }
        },
    )
}

@Composable
private fun Line(text: String, color: Color) {
    Text(text = text, style = LocalSoulbeetTypography.current.bodySm, color = color)
}
