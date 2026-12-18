package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MatchPickerUiState
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import java.util.Locale
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.SheetNoticeBanner
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchCandidate
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferState
import kotlin.math.roundToInt

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TransfersSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onCancelTransfer: (id: String, source: String, backend: String?) -> Unit,
    onDiscardTransfers: (items: List<String>) -> Unit,
    onOpenMatchPicker: (groupId: String, itemKey: String) -> Unit,
    onCloseMatchPicker: () -> Unit,
    onResolveImportChoice: (itemKey: String, choice: FfiImportChoice) -> Unit,
    onReconnect: () -> Unit = {},
    notice: UiNotice? = state.notice,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val snapshot = state.transferSnapshot
    val isConnecting = !state.config.offlineOnly &&
        state.isConnectingTransfersWs &&
        snapshot?.connected != true
    val isDisconnected = !state.config.offlineOnly &&
        !isConnecting &&
        snapshot?.connected != true
    val groups = snapshot?.groups.orEmpty()
    val needsAttention = snapshot?.needsAttentionCount?.toInt() ?: 0
    val discardableItems = remember(snapshot) {
        snapshot?.items.orEmpty().filter { it.canDiscard }.map { it.item }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding(),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 32.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.CloudDownload,
                            contentDescription = null,
                            tint = colors.leafText,
                            modifier = Modifier.size(22.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_transfers_title),
                            style = type.titleLg,
                            color = colors.textPrimary,
                        )
                        if (snapshot?.connected == true && !state.config.offlineOnly) {
                            StatusPill(
                                text = stringResource(R.string.android_transfers_live),
                                containerColor = colors.leafSurface,
                                borderColor = colors.leafSolid.copy(alpha = 0.4f),
                                textColor = colors.leafText,
                            )
                        } else if (isConnecting) {
                            StatusPill(
                                text = stringResource(R.string.android_transfers_connecting),
                                containerColor = colors.surface,
                                borderColor = colors.borderDefault,
                                textColor = colors.textSecondary,
                            )
                        } else if (isDisconnected) {
                            StatusPill(
                                text = stringResource(R.string.android_transfers_disconnected),
                                containerColor = colors.surface,
                                borderColor = colors.borderDefault,
                                textColor = colors.textMuted,
                            )
                        }
                    }

                    if (discardableItems.isNotEmpty() && !state.config.offlineOnly) {
                        OutlinedButton(
                            onClick = { onDiscardTransfers(discardableItems) },
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                            modifier = Modifier.heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.android_transfers_clear_finished),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                }

                if (needsAttention > 0 && !state.config.offlineOnly) {
                    Surface(
                        color = colors.goldSurface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.45f)),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Warning,
                                contentDescription = null,
                                tint = colors.gold,
                                modifier = Modifier.size(18.dp),
                            )
                            Text(
                                text = pluralStringResource(
                                    R.plurals.android_plural_transfers_attention,
                                    needsAttention,
                                    needsAttention,
                                ),
                                style = type.bodySm,
                                color = colors.gold,
                            )
                        }
                    }
                }

                when {
                    state.config.offlineOnly -> {
                        EmptyTransfersCard(
                            title = stringResource(R.string.android_common_offline_only_mode),
                            subtitle = stringResource(R.string.android_transfers_offline_sub),
                        )
                    }

                    isConnecting -> {
                        ConnectingTransfersCard()
                    }

                    isDisconnected -> {
                        DisconnectedTransfersCard(onReconnect = onReconnect)
                    }

                    groups.isEmpty() -> {
                        EmptyTransfersCard(
                            title = stringResource(R.string.android_transfers_empty_title),
                            subtitle = stringResource(R.string.android_transfers_empty_sub),
                        )
                    }

                    else -> {
                        groups.forEach { group ->
                            TransferGroupCard(
                                group = group,
                                matchPicker = state.matchPickerState?.takeIf { it.groupId == group.groupId },
                                onCancelTransfer = onCancelTransfer,
                                onDiscardTransfers = onDiscardTransfers,
                                onOpenMatchPicker = onOpenMatchPicker,
                                onCloseMatchPicker = onCloseMatchPicker,
                                onResolveImportChoice = onResolveImportChoice,
                            )
                        }
                    }
                }
            }

            SheetNoticeBanner(
                notice = notice,
                onDismiss = onDismissNotice,
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }
    }
}

@Composable
private fun ConnectingTransfersCard() {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 22.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            CircularProgressIndicator(
                color = colors.leafSolid,
                strokeWidth = 2.dp,
                modifier = Modifier.size(18.dp),
            )
            Spacer(Modifier.width(10.dp))
            Text(
                text = stringResource(R.string.android_transfers_connecting_msg),
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }
    }
}

@Composable
private fun DisconnectedTransfersCard(
    onReconnect: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 22.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = stringResource(R.string.android_transfers_disconnected_title),
                style = type.body,
                color = colors.textPrimary,
                textAlign = TextAlign.Center,
            )
            Text(
                text = stringResource(R.string.android_transfers_disconnected_sub),
                style = type.bodySm,
                color = colors.textSecondary,
                textAlign = TextAlign.Center,
            )
            OutlinedButton(
                onClick = onReconnect,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.45f)),
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text(
                    text = stringResource(R.string.android_transfers_reconnect),
                    style = type.bodySm,
                    color = colors.leafText,
                )
            }
        }
    }
}

@Composable
private fun EmptyTransfersCard(
    title: String,
    subtitle: String,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 22.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(text = title, style = type.body, color = colors.textPrimary)
            Text(text = subtitle, style = type.bodySm, color = colors.textSecondary)
        }
    }
}

@Composable
private fun TransferGroupCard(
    group: FfiTransferGroup,
    matchPicker: MatchPickerUiState?,
    onCancelTransfer: (id: String, source: String, backend: String?) -> Unit,
    onDiscardTransfers: (items: List<String>) -> Unit,
    onOpenMatchPicker: (groupId: String, itemKey: String) -> Unit,
    onCloseMatchPicker: () -> Unit,
    onResolveImportChoice: (itemKey: String, choice: FfiImportChoice) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val pct = group.progress.roundToInt().coerceIn(0, 100)
    val needsAttention = group.needsAttentionCount > 0u
    val allImported = group.totalCount > 0u && group.completedCount == group.totalCount
    val borderColor = if (needsAttention) {
        colors.gold.copy(alpha = 0.45f)
    } else {
        colors.borderSubtle
    }
    val progressColor = when {
        needsAttention -> colors.gold
        allImported -> colors.leafSolid
        else -> colors.accentText
    }
    val discardKeys = remember(group.items) {
        group.items.filter { it.canDiscard }.map { it.item }
    }

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, borderColor),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.Top,
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            text = group.label,
                            style = type.body,
                            color = colors.textPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = stringResource(
                                R.string.android_transfers_group_progress,
                                group.completedCount.toString(),
                                group.totalCount.toString(),
                                pct.toString(),
                            ),
                            style = type.monoXs,
                            color = colors.textMuted,
                        )
                    }
                    Spacer(Modifier.width(8.dp))
                    StatusPill(
                        text = group.statusLabel,
                        containerColor = when {
                            needsAttention -> colors.goldSurface
                            allImported -> colors.leafSurface
                            group.activeCount > 0u -> colors.accentSurface
                            else -> colors.surfaceHigh
                        },
                        borderColor = when {
                            needsAttention -> colors.gold.copy(alpha = 0.45f)
                            allImported -> colors.leafSolid.copy(alpha = 0.4f)
                            group.activeCount > 0u -> colors.accentText.copy(alpha = 0.4f)
                            else -> colors.borderDefault
                        },
                        textColor = when {
                            needsAttention -> colors.gold
                            allImported -> colors.leafText
                            group.activeCount > 0u -> colors.accentText
                            else -> colors.textSecondary
                        },
                    )
                }

                LinearProgressIndicator(
                    progress = { (pct / 100f).coerceIn(0f, 1f) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(5.dp),
                    color = progressColor,
                    trackColor = colors.surfaceHigh,
                )

                val matchKey = group.matchItemKey
                if (matchKey != null || (discardKeys.isNotEmpty() && group.activeCount == 0u)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (matchKey != null) {
                            val isOpen = matchPicker != null
                            Button(
                                onClick = {
                                    if (isOpen) {
                                        onCloseMatchPicker()
                                    } else {
                                        onOpenMatchPicker(group.groupId, matchKey)
                                    }
                                },
                                shape = SoulbeetShapes.full,
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = colors.goldSurface,
                                    contentColor = colors.gold,
                                ),
                                border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.5f)),
                                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                                modifier = Modifier.heightIn(min = 44.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Filled.Warning,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(Modifier.width(6.dp))
                                Text(
                                    text = if (isOpen) {
                                        stringResource(R.string.android_transfers_hide_picker)
                                    } else {
                                        stringResource(R.string.android_transfers_choose_match)
                                    },
                                    style = type.bodySm,
                                )
                            }
                        }

                        if (discardKeys.isNotEmpty() && group.activeCount == 0u) {
                            OutlinedButton(
                                onClick = { onDiscardTransfers(discardKeys) },
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.borderDefault),
                                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                                modifier = Modifier.heightIn(min = 44.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Filled.DeleteOutline,
                                    contentDescription = null,
                                    tint = colors.textSecondary,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(Modifier.width(4.dp))
                                Text(stringResource(R.string.android_common_discard), style = type.bodySm, color = colors.textSecondary)
                            }
                        }
                    }
                }
            }

            if (matchPicker != null) {
                HorizontalDivider(color = colors.gold.copy(alpha = 0.35f))
                InlineMatchPickerSection(
                    picker = matchPicker,
                    onResolveImportChoice = onResolveImportChoice,
                )
            }

            HorizontalDivider(color = colors.borderSubtle)
            Column(modifier = Modifier.fillMaxWidth()) {
                group.items.forEachIndexed { index, item ->
                    if (index > 0) {
                        HorizontalDivider(color = colors.borderSubtle.copy(alpha = 0.6f))
                    }
                    TransferTrackRow(
                        item = item,
                        onCancel = { onCancelTransfer(item.id, item.source, item.backend) },
                        onDiscard = { onDiscardTransfers(listOf(item.item)) },
                    )
                }
            }
        }
    }
}

@Composable
private fun InlineMatchPickerSection(
    picker: MatchPickerUiState,
    onResolveImportChoice: (itemKey: String, choice: FfiImportChoice) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var mbQuery by remember(picker.itemKey) { mutableStateOf("") }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(stringResource(R.string.android_transfers_match_picker), style = type.body, color = colors.textPrimary)
                Text(
                    text = stringResource(R.string.android_transfers_match_picker_sub),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }
            Spacer(Modifier.width(8.dp))
            OutlinedButton(
                onClick = { onResolveImportChoice(picker.itemKey, FfiImportChoice.AsIs) },
                enabled = !picker.submitting,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.borderDefault),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                modifier = Modifier.heightIn(min = 44.dp),
            ) {
                Text(stringResource(R.string.android_transfers_import_as_is), style = type.bodySm, color = colors.textPrimary)
            }
        }

        when {
            picker.loading -> {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    modifier = Modifier.padding(vertical = 8.dp),
                ) {
                    CircularProgressIndicator(
                        color = colors.leafSolid,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(18.dp),
                    )
                    Text(stringResource(R.string.android_transfers_loading_matches), style = type.bodySm, color = colors.textSecondary)
                }
            }

            picker.error != null -> {
                Text(
                    text = stringResource(R.string.android_transfers_load_matches_error, picker.error),
                    style = type.bodySm,
                    color = colors.crimsonText,
                )
            }

            picker.choices != null -> {
                val candidates = picker.choices.candidates
                if (candidates.isEmpty()) {
                    Text(
                        text = stringResource(R.string.android_transfers_no_auto_matches),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                } else {
                    candidates.take(5).forEach { cand ->
                        MatchCandidateRow(
                            candidate = cand,
                            enabled = !picker.submitting,
                            onSelect = {
                                onResolveImportChoice(
                                    picker.itemKey,
                                    FfiImportChoice.Candidate(
                                        dataSource = cand.dataSource,
                                        id = cand.id,
                                    ),
                                )
                            },
                        )
                    }
                }
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OutlinedTextField(
                value = mbQuery,
                onValueChange = { mbQuery = it },
                placeholder = {
                    Text(
                        text = stringResource(R.string.android_transfers_mb_placeholder),
                        style = type.bodySm,
                        color = colors.textMuted,
                    )
                },
                singleLine = true,
                textStyle = type.bodySm.copy(color = colors.textPrimary),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = colors.leafSolid,
                    unfocusedBorderColor = colors.borderDefault,
                    focusedContainerColor = colors.canvas,
                    unfocusedContainerColor = colors.canvas,
                ),
                modifier = Modifier.weight(1f),
            )
            OutlinedButton(
                onClick = {
                    val trimmed = mbQuery.trim()
                    if (trimmed.isNotEmpty()) {
                        onResolveImportChoice(
                            picker.itemKey,
                            FfiImportChoice.MusicBrainz(query = trimmed),
                        )
                    }
                },
                enabled = !picker.submitting && mbQuery.trim().isNotEmpty(),
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.5f)),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text(stringResource(R.string.android_common_apply), style = type.bodySm, color = colors.accentText)
            }
        }
    }
}

@Composable
private fun MatchCandidateRow(
    candidate: FfiMatchCandidate,
    enabled: Boolean,
    onSelect: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val tracksText = candidate.tracks?.let {
        stringResource(R.string.android_transfers_matched_tracks, it.matched.toString(), it.total.toString())
    }
    val details = buildList {
        candidate.album?.takeIf { it.isNotBlank() }?.let(::add)
        candidate.year?.let { add(it.toString()) }
        candidate.country?.takeIf { it.isNotBlank() }?.let(::add)
        tracksText?.let(::add)
    }.joinToString(" · ")
    val pct = "${candidate.perMille.toInt() / 10}.${candidate.perMille.toInt() % 10}%"

    Surface(
        color = colors.canvas,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = "${candidate.artist} - ${candidate.title}",
                    style = type.bodySm,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (details.isNotEmpty()) {
                    Text(
                        text = details,
                        style = type.monoXs,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (candidate.differs.isNotEmpty()) {
                    Text(
                        text = stringResource(R.string.android_transfers_differs, candidate.differs.joinToString(", ")),
                        style = type.monoXs,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Spacer(Modifier.width(8.dp))
            Column(
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(text = pct, style = type.monoXs, color = colors.leafText)
                Button(
                    onClick = onSelect,
                    enabled = enabled,
                    shape = SoulbeetShapes.full,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.leafSolid,
                        contentColor = colors.leafInk,
                    ),
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                    modifier = Modifier.heightIn(min = 38.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Check,
                        contentDescription = null,
                        modifier = Modifier.size(14.dp),
                    )
                    Spacer(Modifier.width(4.dp))
                    Text(stringResource(R.string.android_common_use), style = type.bodySm)
                }
            }
        }
    }
}

@Composable
private fun TransferTrackRow(
    item: FfiTransferItem,
    onCancel: () -> Unit,
    onDiscard: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val pct = item.progress.roundToInt().coerceIn(0, 100)

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = item.title,
                style = type.bodySm,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val subtitle = buildList {
                if (item.artist.isNotBlank()) add(item.artist)
                if (item.isActive) add("$pct%")
                formatSpeed(item.speedBps)?.let(::add)
            }.joinToString(" · ")
            if (subtitle.isNotEmpty()) {
                Text(
                    text = subtitle,
                    style = type.monoXs,
                    color = colors.textMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            item.error?.takeIf { it.isNotBlank() }?.let { err ->
                Text(
                    text = err,
                    style = type.monoXs,
                    color = colors.crimsonText,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        Spacer(Modifier.width(8.dp))

        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            val (bg, border, fg) = statePillColors(item.state)
            StatusPill(
                text = item.statusLabel,
                containerColor = bg,
                borderColor = border,
                textColor = fg,
            )
            if (item.canCancel) {
                IconButton(
                    onClick = onCancel,
                    modifier = Modifier.size(40.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Close,
                        contentDescription = stringResource(R.string.android_transfers_cancel_cd),
                        tint = colors.textSecondary,
                        modifier = Modifier.size(18.dp),
                    )
                }
            } else if (item.canDiscard) {
                IconButton(
                    onClick = onDiscard,
                    modifier = Modifier.size(40.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.DeleteOutline,
                        contentDescription = stringResource(R.string.android_transfers_discard_cd),
                        tint = colors.textMuted,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun statePillColors(state: FfiTransferState): Triple<Color, Color, Color> {
    val colors = LocalSoulbeetColors.current
    return when (state) {
        FfiTransferState.IN_LIBRARY -> Triple(
            colors.leafSurface,
            colors.leafSolid.copy(alpha = 0.4f),
            colors.leafText,
        )
        FfiTransferState.NEEDS_MATCH -> Triple(
            colors.goldSurface,
            colors.gold.copy(alpha = 0.45f),
            colors.gold,
        )
        FfiTransferState.FAILED -> Triple(
            colors.crimsonSurface,
            colors.crimsonText.copy(alpha = 0.45f),
            colors.crimsonText,
        )
        FfiTransferState.DOWNLOADING, FfiTransferState.ORGANIZING -> Triple(
            colors.accentSurface,
            colors.accentText.copy(alpha = 0.4f),
            colors.accentText,
        )
        FfiTransferState.QUEUED, FfiTransferState.CANCELLED -> Triple(
            colors.surfaceHigh,
            colors.borderDefault,
            colors.textSecondary,
        )
    }
}

@Composable
private fun StatusPill(
    text: String,
    containerColor: Color,
    borderColor: Color,
    textColor: Color,
) {
    val type = LocalSoulbeetTypography.current
    Surface(
        color = containerColor,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, borderColor),
    ) {
        Text(
            text = text,
            style = type.monoXs,
            color = textColor,
            maxLines = 1,
            softWrap = false,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
        )
    }
}

private fun formatSpeed(bps: Double, locale: Locale = Locale.getDefault()): String? {
    if (bps <= 0.0) return null
    return when {
        bps >= 1_048_576.0 -> String.format(locale, "%.1f MB/s", bps / 1_048_576.0)
        bps >= 1024.0 -> String.format(locale, "%.0f KB/s", bps / 1024.0)
        else -> String.format(locale, "%.0f B/s", bps)
    }
}
