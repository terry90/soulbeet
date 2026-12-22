package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.filled.Album
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material.icons.Icons
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedIconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.util.Locale
import kotlin.math.roundToInt
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MatchPickerUiState
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.SheetContent
import org.soulbeet.app.UiNotice
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchCandidate
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferState

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TransfersSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onCancelTransfer: (id: String, source: String, backend: String?) -> Unit,
    onClearHistory: (items: List<String>) -> Unit,
    onDismissTransfers: (items: List<String>) -> Unit,
    onReviewDiscard: (itemKey: String, title: String) -> Unit,
    onCheckDiscardAgain: () -> Unit,
    onConfirmDiscard: () -> Unit,
    onCloseDiscardReview: () -> Unit,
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
    val (over, open) = remember(groups) { groups.partition { it.isHistory } }
    val history = remember(snapshot) { snapshot?.items.orEmpty().filter { it.canClear }.map { it.item } }

    // A discarded import leaves the list with the button that opened its review.
    var reviewed by remember { mutableIntStateOf(-1) }
    var focusNext by remember { mutableIntStateOf(-1) }
    val reviewedItem = state.discardReview?.item
    LaunchedEffect(reviewedItem) {
        if (reviewedItem != null) {
            reviewed = open.indexOfFirst { it.discardItemKey == reviewedItem }
        } else if (reviewed >= 0) {
            focusNext = reviewed.coerceAtMost(open.lastIndex)
            reviewed = -1
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        SheetContent {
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
                        if (isConnecting) {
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

                    IconButton(onClick = onDismiss, modifier = Modifier.size(48.dp)) {
                        Icon(
                            imageVector = Icons.Filled.Close,
                            contentDescription = stringResource(R.string.android_common_close),
                            tint = colors.textSecondary,
                        )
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
                        open.forEachIndexed { nth, group ->
                            key(group.groupId) {
                                val focus = remember { FocusRequester() }
                                LaunchedEffect(focusNext == nth) {
                                    if (focusNext == nth) {
                                        focus.requestFocus()
                                        focusNext = -1
                                    }
                                }
                                TransferGroupCard(
                                    group = group,
                                    matchPicker = state.matchPickerState?.takeIf { it.groupId == group.groupId },
                                    onCancelTransfer = onCancelTransfer,
                                    onDismissTransfers = onDismissTransfers,
                                    onReviewDiscard = { item -> onReviewDiscard(item, group.title) },
                                    onOpenMatchPicker = onOpenMatchPicker,
                                    onCloseMatchPicker = onCloseMatchPicker,
                                    onResolveImportChoice = onResolveImportChoice,
                                    modifier = Modifier
                                        .focusRequester(focus)
                                        .focusGroup(),
                                )
                            }
                        }
                        if (history.isNotEmpty()) {
                            CompletedTransfers(
                                over = over,
                                open = open,
                                count = history.size,
                                onClear = { onClearHistory(history) },
                            )
                        }
                    }
                }
            }
        }
    }

    state.discardReview?.let { review ->
        DiscardReviewDialog(
            review = review,
            onCheckAgain = onCheckDiscardAgain,
            onConfirm = onConfirmDiscard,
            onClose = onCloseDiscardReview,
        )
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
    onDismissTransfers: (items: List<String>) -> Unit,
    onReviewDiscard: (itemKey: String) -> Unit,
    onOpenMatchPicker: (groupId: String, itemKey: String) -> Unit,
    onCloseMatchPicker: () -> Unit,
    onResolveImportChoice: (itemKey: String, choice: FfiImportChoice) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val pct = group.progress.roundToInt().coerceIn(0, 100)
    val matchKey = group.matchItemKey
    val needsAttention = group.needsAttentionCount > 0u
    val single = group.items.singleOrNull()?.takeIf { group.totalCount == 1u }
    val dismissable = remember(group) {
        if (group.canDismiss) group.items.filter { it.canDismiss }.map { it.item } else emptyList()
    }

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, if (needsAttention) colors.gold.copy(alpha = 0.45f) else colors.borderSubtle),
        modifier = modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Row(verticalAlignment = Alignment.Top) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        GroupStatus(group)
                        Spacer(Modifier.height(4.dp))
                        Text(text = group.title, style = type.titleMd, color = colors.textPrimary)
                        val tracks = group.totalCount.toInt()
                        val subtitle = listOfNotNull(
                            group.artist.takeIf { it.isNotBlank() },
                            pluralStringResource(R.plurals.android_plural_tracks, tracks, tracks)
                                .takeIf { single == null },
                        ).joinToString(" · ")
                        if (subtitle.isNotEmpty()) {
                            Text(text = subtitle, style = type.bodySm, color = colors.textSecondary)
                        }
                        single?.let { TrackDetail(it) }
                    }
                    if (single?.canCancel == true) {
                        CancelButton { onCancelTransfer(single.id, single.source, single.backend) }
                    }
                }

                if (group.activeCount > 0u) {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        LinearProgressIndicator(
                            progress = { pct / 100f },
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(5.dp),
                            color = if (needsAttention) colors.gold else colors.accentText,
                            trackColor = colors.surfaceHigh,
                        )
                        Text(
                            text = stringResource(
                                R.string.android_transfers_group_progress,
                                group.completedCount.toString(),
                                group.totalCount.toString(),
                                pct.toString(),
                            ),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                if (single == null) {
                    HorizontalDivider(color = colors.borderSubtle)
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        group.items.forEach { item ->
                            TransferTrackRow(
                                item = item,
                                onCancel = { onCancelTransfer(item.id, item.source, item.backend) },
                            )
                        }
                    }
                    if (matchKey != null || group.discardItemKey != null || dismissable.isNotEmpty()) {
                        HorizontalDivider(color = colors.borderSubtle)
                    }
                }

                if (matchKey != null) {
                    Text(
                        text = stringResource(R.string.android_transfers_choose_match_hint),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End),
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
                                containerColor = colors.gold,
                                contentColor = colors.sunken,
                            ),
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = if (isOpen) {
                                    stringResource(R.string.android_transfers_hide_picker)
                                } else {
                                    stringResource(R.string.android_transfers_choose_match)
                                },
                                style = type.body.copy(fontWeight = FontWeight.SemiBold),
                            )
                        }
                    }
                    if (dismissable.isNotEmpty()) {
                        OutlinedButton(
                            onClick = { onDismissTransfers(dismissable) },
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier.heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.downloads_dismiss),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                    group.discardItemKey?.let { item ->
                        KeptDownloadMenu(title = group.title, onDiscard = { onReviewDiscard(item) })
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
        }
    }
}

@Composable
private fun GroupStatus(group: FfiTransferGroup) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val states = group.items.map { it.state }
    val (icon, label, color) = when {
        FfiTransferState.NEEDS_MATCH in states ->
            Triple(Icons.Filled.Warning, stringResource(R.string.android_transfers_needs_match), colors.gold)
        FfiTransferState.FAILED in states ->
            Triple(Icons.Filled.ErrorOutline, stringResource(R.string.downloads_state_failed), colors.crimsonText)
        else -> Triple(Icons.Filled.CloudDownload, group.statusLabel, colors.accentText)
    }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(imageVector = icon, contentDescription = null, tint = color, modifier = Modifier.size(18.dp))
        Text(text = label, style = type.bodySm.copy(fontWeight = FontWeight.SemiBold), color = color)
    }
}

@Composable
private fun KeptDownloadMenu(title: String, onDiscard: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var expanded by remember { mutableStateOf(false) }
    Box {
        OutlinedIconButton(
            onClick = { expanded = true },
            border = BorderStroke(1.dp, colors.borderDefault),
            modifier = Modifier.size(48.dp),
        ) {
            Icon(
                imageVector = Icons.Filled.MoreVert,
                contentDescription = stringResource(R.string.android_common_more_options_item_cd, title),
                tint = colors.textSecondary,
            )
        }
        DropdownMenu(
            expanded = expanded,
            onDismissRequest = { expanded = false },
            containerColor = colors.surfaceHigh,
        ) {
            DropdownMenuItem(
                text = {
                    Text(
                        text = stringResource(R.string.downloads_discard_files),
                        style = type.bodySm,
                        color = colors.crimsonText,
                    )
                },
                leadingIcon = {
                    Icon(
                        imageVector = Icons.Filled.DeleteOutline,
                        contentDescription = null,
                        tint = colors.crimsonText,
                    )
                },
                onClick = {
                    expanded = false
                    onDiscard()
                },
            )
        }
    }
}

/** What is over, with the way to clear it. [open] albums count for the songs they finished. */
@Composable
private fun CompletedTransfers(
    over: List<FfiTransferGroup>,
    open: List<FfiTransferGroup>,
    count: Int,
    onClear: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val groups = over + open.filter { group -> group.items.any { it.canClear } }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.downloads_state_completed),
                style = type.titleMd,
                color = colors.textPrimary,
                modifier = Modifier
                    .weight(1f)
                    .semantics { heading() },
            )
            OutlinedButton(
                onClick = onClear,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.borderDefault),
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text(
                    text = stringResource(R.string.downloads_clear_history_n, count),
                    style = type.bodySm,
                    color = colors.textPrimary,
                )
            }
        }
        groups.forEach { CompletedRow(it) }
        HorizontalDivider(color = colors.borderSubtle)
        Text(
            text = stringResource(R.string.downloads_clear_history_hint),
            style = type.bodySm,
            color = colors.textSecondary,
        )
    }
}

@Composable
private fun CompletedRow(group: FfiTransferGroup) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val total = group.totalCount.toInt()
    val inLibrary = group.completedCount == group.totalCount
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = if (total == 1) Icons.Filled.MusicNote else Icons.Filled.Album,
            contentDescription = null,
            tint = colors.textMuted,
            modifier = Modifier.size(24.dp),
        )
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(text = group.title, style = type.body, color = colors.textPrimary)
            if (group.artist.isNotBlank()) {
                Text(text = group.artist, style = type.bodySm, color = colors.textSecondary)
            }
        }
        if (inLibrary) {
            Icon(
                imageVector = Icons.Filled.CheckCircle,
                contentDescription = null,
                tint = colors.leafText,
                modifier = Modifier.size(18.dp),
            )
        }
        Text(
            text = when {
                inLibrary -> stringResource(R.string.downloads_in_library_lower)
                group.completedCount == 0u -> stringResource(R.string.downloads_state_cancelled)
                else -> pluralStringResource(
                    R.plurals.downloads_songs_done_of,
                    total,
                    total,
                    group.completedCount.toString(),
                )
            },
            style = type.bodySm,
            color = if (inLibrary) colors.leafText else colors.textSecondary,
        )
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
private fun TransferTrackRow(item: FfiTransferItem, onCancel: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val (icon, tint) = when (item.state) {
        FfiTransferState.IN_LIBRARY -> Icons.Filled.CheckCircle to colors.leafText
        FfiTransferState.FAILED -> Icons.Filled.ErrorOutline to colors.crimsonText
        else -> Icons.Filled.MusicNote to colors.textMuted
    }
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = when (item.state) {
                FfiTransferState.IN_LIBRARY -> stringResource(R.string.downloads_in_library_lower)
                FfiTransferState.FAILED -> stringResource(R.string.downloads_state_failed)
                else -> null
            },
            tint = tint,
            modifier = Modifier.size(18.dp),
        )
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(text = item.title, style = type.body, color = colors.textPrimary)
            TrackDetail(item)
        }
        if (item.canCancel) CancelButton(onCancel)
    }
}

/** How far a moving track is, or why it stopped. */
@Composable
private fun TrackDetail(item: FfiTransferItem) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val progress = when {
        item.isActive -> listOfNotNull(
            item.statusLabel,
            "${item.progress.roundToInt().coerceIn(0, 100)}%",
            formatSpeed(item.speedBps),
        ).joinToString(" · ")
        item.state == FfiTransferState.CANCELLED -> stringResource(R.string.downloads_state_cancelled)
        else -> null
    }
    progress?.let { Text(text = it, style = type.bodySm, color = colors.textSecondary) }
    item.error?.takeIf { it.isNotBlank() }?.let { error ->
        Text(
            text = error,
            style = type.bodySm,
            color = colors.crimsonText,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun CancelButton(onClick: () -> Unit) {
    IconButton(onClick = onClick, modifier = Modifier.size(48.dp)) {
        Icon(
            imageVector = Icons.Filled.Close,
            contentDescription = stringResource(R.string.android_transfers_cancel_cd),
            tint = LocalSoulbeetColors.current.textSecondary,
            modifier = Modifier.size(18.dp),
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
