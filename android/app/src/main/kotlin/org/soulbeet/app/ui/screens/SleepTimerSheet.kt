package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.media.SleepTimerMode
import org.soulbeet.media.SleepTimerState

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SleepTimerSheet(
    sleepTimer: SleepTimerState,
    onDismiss: () -> Unit,
    onSelectMinutes: (Int) -> Unit,
    onSelectEndOfTrack: () -> Unit,
    onExtendMinutes: (Int) -> Unit,
    onCancelTimer: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        PlayerSheetSystemBars()
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .displayCutoutPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Bedtime,
                    contentDescription = null,
                    tint = if (sleepTimer.isActive) colors.accentText else colors.leafText,
                    modifier = Modifier.size(22.dp),
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.android_sleep_timer_title),
                        style = type.titleMd,
                        color = colors.textPrimary,
                    )
                    Text(
                        text = if (sleepTimer.isActive) {
                            sleepTimer.formatHumanRemaining()
                        } else {
                            stringResource(R.string.android_sleep_timer_subtitle)
                        },
                        style = type.bodySm,
                        color = if (sleepTimer.isActive) colors.accentText else colors.textSecondary,
                    )
                }
            }

            if (sleepTimer.isActive) {
                Surface(
                    color = colors.accentSurface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f)),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Column(
                            modifier = Modifier.fillMaxWidth(),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                text = if (sleepTimer.mode == SleepTimerMode.END_OF_TRACK) {
                                    stringResource(R.string.android_sleep_timer_end_of_track)
                                } else {
                                    sleepTimer.formatCompactLabel()
                                },
                                style = type.titleMd,
                                color = colors.accentText,
                            )
                            Text(
                                text = if (sleepTimer.mode == SleepTimerMode.END_OF_TRACK) {
                                    stringResource(R.string.android_sleep_timer_stops_cleanly)
                                } else {
                                    stringResource(R.string.android_sleep_timer_fade_hint)
                                },
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            if (sleepTimer.mode == SleepTimerMode.DURATION) {
                                OutlinedButton(
                                    onClick = { onExtendMinutes(5) },
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.5f)),
                                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                                    modifier = Modifier
                                        .weight(1f)
                                        .heightIn(min = 44.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Filled.Add,
                                        contentDescription = null,
                                        tint = colors.accentText,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Spacer(Modifier.width(4.dp))
                                    Text(
                                        text = "5 ${stringResource(R.string.android_sleep_timer_min_unit)}",
                                        style = type.monoSm,
                                        color = colors.accentText,
                                        maxLines = 1,
                                        softWrap = false,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                            OutlinedButton(
                                onClick = {
                                    onCancelTimer()
                                    onDismiss()
                                },
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
                                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                                modifier = Modifier
                                    .weight(1f)
                                    .heightIn(min = 44.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Filled.Close,
                                    contentDescription = null,
                                    tint = colors.crimsonText,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(Modifier.width(4.dp))
                                Text(
                                    text = stringResource(R.string.android_sleep_timer_turn_off),
                                    style = type.bodySm,
                                    color = colors.crimsonText,
                                    maxLines = 1,
                                    softWrap = false,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            val presets = listOf(15, 30, 45, 60)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                presets.forEach { minutes ->
                    Surface(
                        onClick = {
                            onSelectMinutes(minutes)
                            onDismiss()
                        },
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = 52.dp),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 10.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.Center,
                        ) {
                            Text(
                                text = "$minutes",
                                style = type.titleMd,
                                color = colors.textPrimary,
                            )
                            Text(
                                text = stringResource(R.string.android_sleep_timer_min_unit),
                                style = type.monoXs,
                                color = colors.textMuted,
                            )
                        }
                    }
                }
            }

            Surface(
                onClick = {
                    onSelectEndOfTrack()
                    onDismiss()
                },
                color = if (sleepTimer.mode == SleepTimerMode.END_OF_TRACK) {
                    colors.leafSurface
                } else {
                    colors.surface
                },
                shape = SoulbeetShapes.md,
                border = BorderStroke(
                    1.dp,
                    if (sleepTimer.mode == SleepTimerMode.END_OF_TRACK) {
                        colors.leafText.copy(alpha = 0.55f)
                    } else {
                        colors.borderDefault
                    },
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 52.dp),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.MusicNote,
                        contentDescription = null,
                        tint = if (sleepTimer.mode == SleepTimerMode.END_OF_TRACK) {
                            colors.leafText
                        } else {
                            colors.textSecondary
                        },
                        modifier = Modifier.size(20.dp),
                    )
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = stringResource(R.string.android_sleep_timer_end_of_track),
                            style = type.body,
                            color = if (sleepTimer.mode == SleepTimerMode.END_OF_TRACK) {
                                colors.leafText
                            } else {
                                colors.textPrimary
                            },
                        )
                        Text(
                            text = stringResource(R.string.android_sleep_timer_end_of_track_sub),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
            }
        }
    }
}
