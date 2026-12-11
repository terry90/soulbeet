package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.LivingMixFilterTab
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.MixSleeveBackdrop
import org.soulbeet.app.ui.components.MixSleeveLayout
import org.soulbeet.app.ui.components.mixSleeveSpecFor

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LivingMixesView(
    vibeState: VibeStudioUiState,
    isOfflineOnly: Boolean,
    isAdmin: Boolean = false,
    onSelectFilterTab: (LivingMixFilterTab) -> Unit,
    onNewMix: () -> Unit,
    onPlayMix: (ContextualMixDefinitionUi) -> Unit,
    onToggleEnabled: (ContextualMixDefinitionUi, Boolean) -> Unit,
    onDuplicateMix: (ContextualMixDefinitionUi) -> Unit,
    onEditMix: (ContextualMixDefinitionUi) -> Unit,
    onTuneMix: (ContextualMixDefinitionUi) -> Unit,
    onDeleteMix: (ContextualMixDefinitionUi) -> Unit,
    onRetryLoad: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var pendingDeleteMix by remember { mutableStateOf<ContextualMixDefinitionUi?>(null) }

    val customMixes = remember(vibeState.mixDefinitions) {
        vibeState.mixDefinitions.filter { it.isPersonalCustom }
    }
    val globalMixes = remember(vibeState.mixDefinitions) {
        vibeState.mixDefinitions.filterNot { it.isPersonalCustom }
    }
    val hasSharedCustomGlobal = remember(globalMixes) {
        globalMixes.any { !it.builtIn }
    }
    val showCustom = vibeState.mixFilterTab == LivingMixFilterTab.ALL ||
        vibeState.mixFilterTab == LivingMixFilterTab.CUSTOM
    val showBuiltIn = vibeState.mixFilterTab == LivingMixFilterTab.ALL ||
        vibeState.mixFilterTab == LivingMixFilterTab.BUILTIN

    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        // Header + New Mix button
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = "Living Mixes Studio",
                    style = type.titleMd,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "Mixes that refresh automatically by time, weather, and mood.",
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }
            Button(
                onClick = onNewMix,
                enabled = !isOfflineOnly,
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.leafSolid,
                    contentColor = colors.leafInk,
                    disabledContainerColor = colors.surfaceHigh,
                    disabledContentColor = colors.textMuted,
                ),
                shape = SoulbeetShapes.full,
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
                modifier = Modifier.heightIn(min = 44.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Add,
                    contentDescription = null,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(Modifier.width(4.dp))
                Text(
                    text = "New Mix",
                    style = type.bodySm.copy(fontWeight = FontWeight.Bold),
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }

        // Filter Chips
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StudioFilterChip(
                label = LivingMixFilterTab.ALL.label,
                countText = vibeState.mixDefinitions.size.toString(),
                selected = vibeState.mixFilterTab == LivingMixFilterTab.ALL,
                onClick = { onSelectFilterTab(LivingMixFilterTab.ALL) },
            )
            StudioFilterChip(
                label = LivingMixFilterTab.CUSTOM.label,
                countText = customMixes.size.toString(),
                selected = vibeState.mixFilterTab == LivingMixFilterTab.CUSTOM,
                onClick = { onSelectFilterTab(LivingMixFilterTab.CUSTOM) },
            )
            StudioFilterChip(
                label = LivingMixFilterTab.BUILTIN.label,
                countText = globalMixes.size.toString(),
                selected = vibeState.mixFilterTab == LivingMixFilterTab.BUILTIN,
                onClick = { onSelectFilterTab(LivingMixFilterTab.BUILTIN) },
            )
        }

        if (isOfflineOnly) {
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.sm,
                border = BorderStroke(1.dp, colors.borderSubtle),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    text = "Offline mode is on. Connect to your server to edit or toggle Living Mixes.",
                    style = type.bodySm,
                    color = colors.textSecondary,
                    modifier = Modifier.padding(12.dp),
                )
            }
        }

        if (vibeState.mixDefinitionsLoading && vibeState.mixDefinitions.isEmpty()) {
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderSubtle),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(18.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    CircularProgressIndicator(
                        color = colors.leafSolid,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(20.dp),
                    )
                    Text(
                        text = "Loading your Living Mixes...",
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
            }
        } else if (vibeState.mixDefinitionsError != null && vibeState.mixDefinitions.isEmpty()) {
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderDefault),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Text(
                        text = vibeState.mixDefinitionsError,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        modifier = Modifier.weight(1f),
                    )
                    if (!isOfflineOnly) {
                        OutlinedButton(onClick = onRetryLoad) {
                            Text("Retry", style = type.bodySm, color = colors.leafText)
                        }
                    }
                }
            }
        } else {
            if (showCustom) {
                MixGroupHeader(
                    title = "Your Personal Mixes",
                    countSummary = "${customMixes.count { it.enabled }} of ${customMixes.size} active",
                )
                if (customMixes.isEmpty()) {
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(18.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = "No personal mixes yet",
                                style = type.body.copy(fontWeight = FontWeight.SemiBold),
                                color = colors.textPrimary,
                            )
                            Text(
                                text = "Save a session from Play a Mood or duplicate any built-in mix below.",
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                            OutlinedButton(
                                onClick = onNewMix,
                                enabled = !isOfflineOnly,
                                shape = SoulbeetShapes.full,
                            ) {
                                Text(
                                    text = "Open Play a Mood",
                                    style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                                    color = colors.leafText,
                                )
                            }
                        }
                    }
                } else {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        customMixes.forEach { mix ->
                            LivingMixCard(
                                mix = mix,
                                isAdmin = isAdmin,
                                isMutating = mix.slug in vibeState.mutatingMixSlugs,
                                isOfflineOnly = isOfflineOnly,
                                onPlay = { onPlayMix(mix) },
                                onToggleEnabled = { enabled -> onToggleEnabled(mix, enabled) },
                                onDuplicate = { onDuplicateMix(mix) },
                                onEdit = { onEditMix(mix) },
                                onTune = { onTuneMix(mix) },
                                onRequestDelete = { pendingDeleteMix = mix },
                            )
                        }
                    }
                }
            }

            if (showBuiltIn && globalMixes.isNotEmpty()) {
                MixGroupHeader(
                    title = if (hasSharedCustomGlobal) "Built-in & Shared Mixes" else "Built-in Mixes",
                    countSummary = "${globalMixes.count { it.enabled }} of ${globalMixes.size} active",
                )
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    globalMixes.forEach { mix ->
                        LivingMixCard(
                            mix = mix,
                            isAdmin = isAdmin,
                            isMutating = mix.slug in vibeState.mutatingMixSlugs,
                            isOfflineOnly = isOfflineOnly,
                            onPlay = { onPlayMix(mix) },
                            onToggleEnabled = { enabled -> onToggleEnabled(mix, enabled) },
                            onDuplicate = { onDuplicateMix(mix) },
                            onEdit = { onEditMix(mix) },
                            onTune = { onTuneMix(mix) },
                            onRequestDelete = { pendingDeleteMix = mix },
                        )
                    }
                }
            }
        }
    }

    pendingDeleteMix?.let { mix ->
        AlertDialog(
            onDismissRequest = { pendingDeleteMix = null },
            containerColor = colors.surfaceHigh,
            titleContentColor = colors.textPrimary,
            textContentColor = colors.textSecondary,
            title = {
                Text(
                    text = "Delete Living Mix?",
                    style = type.titleMd,
                )
            },
            text = {
                Text(
                    text = "Remove \"${mix.displayTitle}\" from your Living Mixes Studio? Your library songs will never be deleted.",
                    style = type.bodySm,
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        pendingDeleteMix = null
                        onDeleteMix(mix)
                    },
                ) {
                    Text(
                        text = "Delete Mix",
                        style = type.bodySm.copy(fontWeight = FontWeight.Bold),
                        color = colors.crimsonText,
                    )
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingDeleteMix = null }) {
                    Text(
                        text = "Cancel",
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
            },
        )
    }
}

@Composable
private fun MixGroupHeader(
    title: String,
    countSummary: String,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(
            text = title,
            style = type.body.copy(fontWeight = FontWeight.SemiBold),
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Spacer(Modifier.width(8.dp))
        Text(
            text = countSummary,
            style = type.monoXs,
            color = colors.textMuted,
            maxLines = 1,
            softWrap = false,
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LivingMixCard(
    mix: ContextualMixDefinitionUi,
    isAdmin: Boolean,
    isMutating: Boolean,
    isOfflineOnly: Boolean,
    onPlay: () -> Unit,
    onToggleEnabled: (Boolean) -> Unit,
    onDuplicate: () -> Unit,
    onEdit: () -> Unit,
    onTune: () -> Unit,
    onRequestDelete: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val cardAlpha = if (mix.enabled) 1f else 0.68f
    val rulePills = remember(mix) { mix.ruleSummaryPills() }
    val scheduleText = remember(mix) { mix.scheduleSummary() }
    val customAccent = mix.selectionRules?.accent?.trim()?.takeIf { it.isNotEmpty() }
    val sleeveSpec = remember(mix.slug, customAccent) { mixSleeveSpecFor(mix.slug, customAccent) }
    val canEdit = mix.canEdit(isAdmin)
    val canDelete = mix.canDelete(isAdmin)

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, if (mix.enabled) colors.borderDefault else colors.borderSubtle),
        modifier = Modifier
            .fillMaxWidth()
            .alpha(cardAlpha),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.Top,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Surface(
                    shape = SoulbeetShapes.sm,
                    border = BorderStroke(
                        width = if (customAccent != null) 1.5.dp else 1.dp,
                        color = if (customAccent != null) sleeveSpec.borderColor else colors.borderSubtle,
                    ),
                    modifier = Modifier.size(56.dp),
                ) {
                    MixSleeveBackdrop(
                        slug = mix.slug,
                        layout = MixSleeveLayout.SQUARE,
                        isActive = false,
                        accentOverride = customAccent,
                        modifier = Modifier.size(56.dp),
                    )
                }

                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = mix.displayTitle,
                            style = type.body.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Switch(
                            checked = mix.enabled,
                            onCheckedChange = onToggleEnabled,
                            enabled = !isOfflineOnly && !isMutating,
                            colors = SwitchDefaults.colors(
                                checkedThumbColor = colors.leafInk,
                                checkedTrackColor = colors.leafSolid,
                                uncheckedThumbColor = colors.textMuted,
                                uncheckedTrackColor = colors.surfaceHigh,
                                uncheckedBorderColor = colors.borderDefault,
                            ),
                        )
                    }
                    Text(
                        text = mix.displayDescription,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = if (mix.enabled) "ACTIVE" else "MUTED",
                            style = type.monoXs,
                            color = if (mix.enabled) colors.leafText else colors.textMuted,
                            maxLines = 1,
                            softWrap = false,
                        )
                        Text(
                            text = "${mix.targetTracks} target songs",
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }

            // Schedule, Weather & Vibe summary pills
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Surface(
                    color = colors.surfaceHigh,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Schedule,
                            contentDescription = null,
                            tint = colors.textMuted,
                            modifier = Modifier.size(12.dp),
                        )
                        Text(
                            text = scheduleText,
                            style = type.monoXs,
                            color = colors.textSecondary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }

                mix.weatherConditions.forEach { weather ->
                    Surface(
                        color = colors.accentSurface,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
                    ) {
                        Text(
                            text = weather.label,
                            style = type.monoXs,
                            color = colors.accentText,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                        )
                    }
                }

                rulePills.forEach { pill ->
                    Surface(
                        color = colors.surfaceLow,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Text(
                            text = pill,
                            style = type.monoXs,
                            color = colors.textSecondary,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                        )
                    }
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            // Action row (wraps cleanly on narrow 360dp widths!)
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Button(
                    onClick = onPlay,
                    enabled = !isMutating,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.leafSolid,
                        contentColor = colors.leafInk,
                    ),
                    shape = SoulbeetShapes.full,
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                    modifier = Modifier.heightIn(min = 38.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.PlayArrow,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(Modifier.width(4.dp))
                    Text(
                        text = "Play",
                        style = type.bodySm.copy(fontWeight = FontWeight.Bold),
                        maxLines = 1,
                        softWrap = false,
                    )
                }

                if (!canEdit) {
                    OutlinedButton(
                        onClick = onDuplicate,
                        enabled = !isOfflineOnly && !isMutating,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                        modifier = Modifier.heightIn(min = 38.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.ContentCopy,
                            contentDescription = null,
                            tint = colors.textPrimary,
                            modifier = Modifier.size(14.dp),
                        )
                        Spacer(Modifier.width(5.dp))
                        Text(
                            text = "Duplicate & Customize",
                            style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                            color = colors.textPrimary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                } else {
                    OutlinedButton(
                        onClick = onEdit,
                        enabled = !isOfflineOnly && !isMutating,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                        modifier = Modifier.heightIn(min = 38.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Edit,
                            contentDescription = null,
                            tint = colors.textPrimary,
                            modifier = Modifier.size(14.dp),
                        )
                        Spacer(Modifier.width(5.dp))
                        Text(
                            text = "Edit",
                            style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                            color = colors.textPrimary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }

                    TextButton(
                        onClick = onTune,
                        enabled = !isOfflineOnly && !isMutating,
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp),
                        modifier = Modifier.heightIn(min = 38.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Tune,
                            contentDescription = null,
                            tint = colors.textSecondary,
                            modifier = Modifier.size(15.dp),
                        )
                        Spacer(Modifier.width(4.dp))
                        Text(
                            text = "Tune",
                            style = type.bodySm,
                            color = colors.textSecondary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }

                    if (!mix.isPersonalCustom) {
                        TextButton(
                            onClick = onDuplicate,
                            enabled = !isOfflineOnly && !isMutating,
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp),
                            modifier = Modifier.heightIn(min = 38.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.ContentCopy,
                                contentDescription = null,
                                tint = colors.textSecondary,
                                modifier = Modifier.size(14.dp),
                            )
                            Spacer(Modifier.width(4.dp))
                            Text(
                                text = "Duplicate & Customize",
                                style = type.bodySm,
                                color = colors.textSecondary,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }

                    if (canDelete) {
                        TextButton(
                            onClick = onRequestDelete,
                            enabled = !isOfflineOnly && !isMutating,
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp),
                            modifier = Modifier.heightIn(min = 38.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.DeleteOutline,
                                contentDescription = null,
                                tint = colors.crimsonText,
                                modifier = Modifier.size(15.dp),
                            )
                            Spacer(Modifier.width(4.dp))
                            Text(
                                text = "Delete",
                                style = type.bodySm,
                                color = colors.crimsonText,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
            }
        }
    }
}
