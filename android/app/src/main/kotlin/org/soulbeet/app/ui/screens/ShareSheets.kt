package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.automirrored.filled.QueueMusic
import androidx.compose.material.icons.filled.Album
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.QueuePlayNext
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.ForegroundShareBannerUi
import org.soulbeet.app.NotificationsInboxUiState
import org.soulbeet.app.R
import org.soulbeet.app.ShareHistoryUiState
import org.soulbeet.app.ShareSheetUiState
import org.soulbeet.app.ShareTarget
import org.soulbeet.app.SharedBatchUiState
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.ShareScanStatusTone
import org.soulbeet.app.data.alreadyHasAll
import org.soulbeet.app.data.formatShareLinkMode
import org.soulbeet.app.data.formatShareScanStatus
import org.soulbeet.app.data.formatShareTimestamp
import org.soulbeet.app.data.hasPartial
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.EqualWidthActions
import org.soulbeet.app.ui.components.InlineSheetNotice
import org.soulbeet.app.ui.components.SheetNoticeBanner
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.core.FfiShareBatchDetail
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.core.FfiShareHistoryEntry
import org.soulbeet.core.FfiShareTrackEntry
import org.soulbeet.core.FfiShareTracksResponse
import org.soulbeet.core.FfiUserNotification
import java.util.Locale

private data class RecipientResultSummary(
    val recipientUserId: String,
    val recipientUsername: String,
    val sharedCount: Int,
    val existingCount: Int,
    val failedCount: Int,
    val linkMode: String?,
    val firstError: String?,
)

private fun groupEntriesByRecipient(entries: List<FfiShareTrackEntry>): List<RecipientResultSummary> {
    val grouped = LinkedHashMap<String, MutableList<FfiShareTrackEntry>>()
    entries.forEach { entry ->
        grouped.getOrPut(entry.recipientUserId) { mutableListOf() }.add(entry)
    }
    return grouped.map { (recipientId, rows) ->
        var shared = 0
        var existing = 0
        var failed = 0
        var mode: String? = null
        var err: String? = null
        rows.forEach { row ->
            when (row.status.lowercase(Locale.ROOT)) {
                "shared", "would_share" -> shared++
                "already_in_library" -> existing++
                else -> failed++
            }
            if (mode == null && !row.linkMode.isNullOrBlank()) {
                mode = row.linkMode
            }
            if (err == null && !row.error.isNullOrBlank()) {
                err = row.error
            }
        }
        RecipientResultSummary(
            recipientUserId = recipientId,
            recipientUsername = rows.firstOrNull()?.recipientUsername ?: recipientId,
            sharedCount = shared,
            existingCount = existing,
            failedCount = failed,
            linkMode = mode,
            firstError = err,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ShareBottomSheet(
    shareState: ShareSheetUiState,
    notice: UiNotice?,
    onDismissNotice: () -> Unit,
    onDismiss: () -> Unit,
    onRetryLoadRecipients: () -> Unit,
    onToggleRecipient: (String) -> Unit,
    onSelectAllRecipients: () -> Unit,
    onClearRecipients: () -> Unit,
    onSubmitShare: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isSubmittingRef = rememberUpdatedState(shareState.isSubmitting)
    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = true,
        confirmValueChange = { value -> !(value == SheetValue.Hidden && isSubmittingRef.value) },
    )

    ModalBottomSheet(
        onDismissRequest = { if (!shareState.isSubmitting) onDismiss() },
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
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                // Header
                ShareTargetHeader(target = shareState.target)

                HorizontalDivider(color = colors.borderSubtle)

                val result = shareState.result
                when {
                    result != null -> {
                        ShareResultContent(
                            result = result,
                            onDone = onDismiss,
                        )
                    }

                    shareState.isLoadingRecipients -> {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 28.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(Modifier.width(10.dp))
                            Text(
                                text = stringResource(R.string.android_share_loading_recipients),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }

                    shareState.recipientsError != null -> {
                        Surface(
                            color = colors.crimsonSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Text(
                                    text = shareState.recipientsError,
                                    style = type.bodySm,
                                    color = colors.crimsonText,
                                )
                                OutlinedButton(
                                    onClick = onRetryLoadRecipients,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
                                    modifier = Modifier.heightIn(min = 48.dp),
                                ) {
                                    Text(
                                        text = stringResource(R.string.android_common_retry),
                                        style = type.bodySm,
                                        color = colors.textPrimary,
                                    )
                                }
                            }
                        }
                    }

                    shareState.shareableTrackCount == 0 -> {
                        val blockedTitle = stringResource(
                            when (shareState.target) {
                                is ShareTarget.Album -> R.string.android_share_cannot_album
                                is ShareTarget.Track -> R.string.android_share_cannot_track
                            },
                        )
                        val blockedDetail = shareState.blockedMessage
                            ?.takeIf { it.isNotBlank() }
                            ?: stringResource(R.string.android_share_ineligible_fallback)
                        Surface(
                            color = colors.goldSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.45f)),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Text(
                                    text = blockedTitle,
                                    style = type.body,
                                    color = colors.gold,
                                )
                                Text(
                                    text = blockedDetail,
                                    style = type.bodySm,
                                    color = colors.gold,
                                )
                            }
                        }
                        OutlinedButton(
                            onClick = onDismiss,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.android_common_close),
                                style = type.body,
                                color = colors.textPrimary,
                            )
                        }
                    }

                    shareState.recipients.isEmpty() -> {
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                text = stringResource(R.string.android_share_no_recipients),
                                style = type.bodySm,
                                color = colors.textSecondary,
                                modifier = Modifier.padding(16.dp),
                            )
                        }
                        OutlinedButton(
                            onClick = onDismiss,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.android_common_close),
                                style = type.body,
                                color = colors.textPrimary,
                            )
                        }
                    }

                    else -> {
                        val shareableRecipients = shareState.recipients.filter { !it.alreadyHasAll() }
                        val allSelected = shareableRecipients.isNotEmpty() &&
                            shareableRecipients.all { it.userId in shareState.selectedRecipientIds }
                        val everyoneHasIt = shareableRecipients.isEmpty()

                        if (shareState.unshareableTrackCount > 0) {
                            val skipped = shareState.unshareableTrackCount
                            val detail = shareState.blockedMessage
                                ?.takeIf { it.isNotBlank() }
                                ?: stringResource(R.string.android_share_skipped_fallback)
                            Surface(
                                color = colors.goldSurface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.45f)),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text(
                                    text = pluralStringResource(
                                        R.plurals.android_plural_share_skipped,
                                        skipped,
                                        skipped,
                                        detail,
                                    ),
                                    style = type.bodySm,
                                    color = colors.gold,
                                    modifier = Modifier.padding(12.dp),
                                )
                            }
                        }

                        if (shareableRecipients.size > 1) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = stringResource(R.string.android_share_recipients_upper),
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                )
                                TextButton(
                                    onClick = {
                                        if (allSelected) onClearRecipients() else onSelectAllRecipients()
                                    },
                                    enabled = !shareState.isSubmitting,
                                    modifier = Modifier.heightIn(min = 48.dp),
                                ) {
                                    Text(
                                        text = stringResource(
                                            if (allSelected) {
                                                R.string.android_share_clear_all
                                            } else {
                                                R.string.android_share_select_all
                                            },
                                        ),
                                        style = type.bodySm,
                                        color = if (shareState.isSubmitting) colors.textDisabled else colors.leafText,
                                    )
                                }
                            }
                        }

                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 320.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            items(shareState.recipients, key = { "share_rec_${it.userId}" }) { recipient ->
                                val alreadyHas = recipient.alreadyHasAll()
                                val partialLabel = if (recipient.hasPartial()) {
                                    stringResource(
                                        R.string.android_share_has_of_total,
                                        recipient.ownedTrackCount.toString(),
                                        recipient.totalTrackCount.toString(),
                                    )
                                } else {
                                    null
                                }
                                val isSelected = !alreadyHas && recipient.userId in shareState.selectedRecipientIds
                                Surface(
                                    onClick = { onToggleRecipient(recipient.userId) },
                                    enabled = !shareState.isSubmitting && !alreadyHas,
                                    color = when {
                                        alreadyHas -> colors.surface.copy(alpha = 0.7f)
                                        isSelected -> colors.leafSurface
                                        else -> colors.surface
                                    },
                                    shape = SoulbeetShapes.md,
                                    border = BorderStroke(
                                        1.dp,
                                        if (isSelected) colors.leafSolid else colors.borderSubtle,
                                    ),
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = 52.dp),
                                ) {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 12.dp, vertical = 8.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    ) {
                                        if (alreadyHas) {
                                            Box(
                                                modifier = Modifier.size(24.dp),
                                                contentAlignment = Alignment.Center,
                                            ) {
                                                Icon(
                                                    imageVector = Icons.Filled.Check,
                                                    contentDescription = stringResource(R.string.android_share_already_in_lib_cd),
                                                    tint = colors.leafText,
                                                    modifier = Modifier.size(18.dp),
                                                )
                                            }
                                        } else {
                                            Checkbox(
                                                checked = isSelected,
                                                onCheckedChange = null,
                                                enabled = !shareState.isSubmitting,
                                                colors = CheckboxDefaults.colors(
                                                    checkedColor = colors.leafSolid,
                                                    checkmarkColor = colors.leafInk,
                                                    uncheckedColor = colors.borderStrong,
                                                ),
                                            )
                                        }
                                        Box(
                                            modifier = Modifier
                                                .size(32.dp)
                                                .clip(CircleShape)
                                                .background(
                                                    if (isSelected) colors.leafSolid.copy(alpha = 0.22f)
                                                    else colors.surfaceHigh,
                                                ),
                                            contentAlignment = Alignment.Center,
                                        ) {
                                            Text(
                                                text = recipient.username.trim().firstOrNull()?.uppercase() ?: "?",
                                                style = type.monoSm,
                                                color = if (isSelected) colors.leafText else colors.textSecondary,
                                            )
                                        }
                                        Text(
                                            text = recipient.username,
                                            style = type.body,
                                            color = if (alreadyHas) colors.textSecondary else colors.textPrimary,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.weight(1f),
                                        )
                                        if (alreadyHas) {
                                            Surface(
                                                color = colors.surfaceHigh,
                                                shape = SoulbeetShapes.full,
                                                border = BorderStroke(1.dp, colors.borderDefault),
                                            ) {
                                                Text(
                                                    text = stringResource(R.string.android_common_in_library_upper),
                                                    style = type.monoXs,
                                                    color = colors.textSecondary,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                                )
                                            }
                                        } else if (partialLabel != null) {
                                            Surface(
                                                color = colors.goldSurface,
                                                shape = SoulbeetShapes.full,
                                                border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.4f)),
                                            ) {
                                                Text(
                                                    text = partialLabel,
                                                    style = type.monoXs,
                                                    color = colors.gold,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if (everyoneHasIt) {
                            Text(
                                text = stringResource(
                                    when (shareState.target) {
                                        is ShareTarget.Album -> R.string.android_share_everyone_has_album
                                        is ShareTarget.Track -> R.string.android_share_everyone_has_track
                                    },
                                ),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                            OutlinedButton(
                                onClick = onDismiss,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.borderDefault),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp),
                            ) {
                                Text(
                                    text = stringResource(R.string.android_common_close),
                                    style = type.body,
                                    color = colors.textPrimary,
                                )
                            }
                        } else {
                            if (shareState.submitError != null) {
                                Surface(
                                    color = colors.crimsonSurface,
                                    shape = SoulbeetShapes.md,
                                    border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Text(
                                        text = shareState.submitError,
                                        style = type.bodySm,
                                        color = colors.crimsonText,
                                        modifier = Modifier.padding(12.dp),
                                    )
                                }
                            }

                            val selectedCount = shareState.selectedRecipientIds.size
                            val ctaLabel = if (selectedCount == 0) {
                                stringResource(R.string.android_common_share)
                            } else {
                                pluralStringResource(
                                    R.plurals.android_plural_share_with_users,
                                    selectedCount,
                                    selectedCount,
                                )
                            }

                            Button(
                                onClick = onSubmitShare,
                                enabled = selectedCount > 0 && !shareState.isSubmitting,
                                shape = SoulbeetShapes.full,
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = colors.leafSolid,
                                    contentColor = colors.leafInk,
                                    disabledContainerColor = colors.surface,
                                    disabledContentColor = colors.textDisabled,
                                ),
                                contentPadding = PaddingValues(horizontal = 20.dp, vertical = 12.dp),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp),
                            ) {
                                if (shareState.isSubmitting) {
                                    CircularProgressIndicator(
                                        color = colors.leafInk,
                                        strokeWidth = 2.dp,
                                        modifier = Modifier.size(18.dp),
                                    )
                                    Spacer(Modifier.width(8.dp))
                                    Text(text = stringResource(R.string.android_share_sharing), style = type.body)
                                } else {
                                    Icon(
                                        imageVector = Icons.Filled.Share,
                                        contentDescription = null,
                                        modifier = Modifier.size(18.dp),
                                    )
                                    Spacer(Modifier.width(8.dp))
                                    Text(text = ctaLabel, style = type.body)
                                }
                            }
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
private fun ShareTargetHeader(target: ShareTarget) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            text = stringResource(
                when (target) {
                    is ShareTarget.Track -> R.string.android_share_track_title
                    is ShareTarget.Album -> R.string.android_share_album_title
                },
            ),
            style = type.titleMd,
            color = colors.textPrimary,
        )
        when (target) {
            is ShareTarget.Track -> {
                Text(
                    text = "${target.title} · ${target.artist}",
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            is ShareTarget.Album -> {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    val subtitle = if (!target.artist.isNullOrBlank()) {
                        "${target.title} · ${target.artist}"
                    } else {
                        target.title
                    }
                    Text(
                        text = subtitle,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                    ) {
                        Text(
                            text = pluralStringResource(
                                R.plurals.android_plural_tracks_upper,
                                target.trackCount,
                                target.trackCount,
                            ),
                            style = type.monoXs,
                            color = colors.textSecondary,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ShareResultContent(
    result: FfiShareTracksResponse,
    onDone: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val recipientSummaries = remember(result.entries) { groupEntriesByRecipient(result.entries) }

    val allFailed = result.failedCount > 0uL &&
        result.sharedCount == 0uL &&
        result.alreadyInLibraryCount == 0uL
    val hasPartialFailure = result.failedCount > 0uL && !allFailed

    val bannerBg = when {
        allFailed -> colors.crimsonSurface
        hasPartialFailure -> colors.goldSurface
        else -> colors.leafSurface
    }
    val bannerTint = when {
        allFailed -> colors.crimsonText
        hasPartialFailure -> colors.gold
        else -> colors.leafText
    }
    val bannerTitle = stringResource(
        when {
            allFailed -> R.string.android_share_result_failed
            hasPartialFailure -> R.string.android_share_result_partial
            result.sharedCount > 0uL -> R.string.android_share_result_success
            result.alreadyInLibraryCount > 0uL -> R.string.android_share_result_existing
            else -> R.string.android_share_result_done
        },
    )

    Surface(
        color = bannerBg,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, bannerTint.copy(alpha = 0.4f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = bannerTitle,
                style = type.body,
                color = bannerTint,
            )
            Row(
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(R.string.android_share_count_shared_upper, result.sharedCount.toInt()),
                    style = type.monoXs,
                    color = colors.leafText,
                )
                if (result.alreadyInLibraryCount > 0uL) {
                    Text(
                        text = stringResource(R.string.android_share_count_existing_upper, result.alreadyInLibraryCount.toInt()),
                        style = type.monoXs,
                        color = colors.textSecondary,
                    )
                }
                if (result.failedCount > 0uL) {
                    Text(
                        text = stringResource(R.string.android_share_count_failed_upper, result.failedCount.toInt()),
                        style = type.monoXs,
                        color = colors.crimsonText,
                    )
                }
            }
            val rawScanStatus = result.scanStatus?.takeIf { it.isNotBlank() }
            if (rawScanStatus != null) {
                val (scanText, scanTone) = remember(rawScanStatus) {
                    formatShareScanStatus(rawScanStatus)
                }
                val scanColor = when (scanTone) {
                    ShareScanStatusTone.SUCCESS -> colors.leafText
                    ShareScanStatusTone.WARNING -> colors.gold
                    ShareScanStatusTone.ERROR -> colors.crimsonText
                    ShareScanStatusTone.NEUTRAL -> colors.textSecondary
                }
                Text(
                    text = scanText,
                    style = type.bodySm,
                    color = scanColor,
                )
            }
        }
    }

    if (recipientSummaries.isNotEmpty()) {
        LazyColumn(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 300.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            items(recipientSummaries, key = { "res_${it.recipientUserId}" }) { summary ->
                val (badgeLabel, badgeBg, badgeFg) = when {
                    summary.failedCount > 0 && summary.sharedCount == 0 && summary.existingCount == 0 ->
                        Triple(stringResource(R.string.android_share_status_failed), colors.crimsonSurface, colors.crimsonText)
                    summary.failedCount > 0 ->
                        Triple(stringResource(R.string.android_share_status_partial), colors.goldSurface, colors.gold)
                    summary.sharedCount > 0 ->
                        Triple(stringResource(R.string.android_share_status_shared), colors.leafSurface, colors.leafText)
                    else ->
                        Triple(stringResource(R.string.android_common_in_library_upper), colors.surfaceHigh, colors.textSecondary)
                }

                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = summary.recipientUsername,
                                style = type.body,
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            Spacer(Modifier.width(8.dp))
                            Surface(
                                color = badgeBg,
                                shape = SoulbeetShapes.full,
                            ) {
                                Text(
                                    text = badgeLabel,
                                    style = type.monoXs,
                                    color = badgeFg,
                                    maxLines = 1,
                                    softWrap = false,
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                )
                            }
                        }

                        val totalRows = summary.sharedCount + summary.existingCount + summary.failedCount
                        if (totalRows > 1 || !summary.linkMode.isNullOrBlank()) {
                            val parts = buildList {
                                if (totalRows > 1) {
                                    if (summary.sharedCount > 0) add(stringResource(R.string.android_share_summary_shared, summary.sharedCount))
                                    if (summary.existingCount > 0) add(stringResource(R.string.android_share_summary_existing, summary.existingCount))
                                    if (summary.failedCount > 0) add(stringResource(R.string.android_share_summary_failed, summary.failedCount))
                                }
                                summary.linkMode?.takeIf { it.isNotBlank() }?.let {
                                    add(formatShareLinkMode(it))
                                }
                            }
                            if (parts.isNotEmpty()) {
                                Text(
                                    text = parts.joinToString(" · "),
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                )
                            }
                        }

                        if (!summary.firstError.isNullOrBlank()) {
                            Text(
                                text = summary.firstError,
                                style = type.bodySm,
                                color = colors.crimsonText,
                            )
                        }
                    }
                }
            }
        }
    }

    Button(
        onClick = onDone,
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = colors.leafSolid,
            contentColor = colors.leafInk,
        ),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp),
    ) {
        Icon(
            imageVector = Icons.Filled.Check,
            contentDescription = null,
            modifier = Modifier.size(18.dp),
        )
        Spacer(Modifier.width(6.dp))
        Text(text = stringResource(R.string.android_common_done), style = type.body)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ShareHistorySheet(
    historyState: ShareHistoryUiState,
    currentUsername: String,
    notice: UiNotice?,
    onDismissNotice: () -> Unit,
    onDismiss: () -> Unit,
    onSelectDirection: (FfiShareDirection) -> Unit,
    onRefresh: () -> Unit,
    onOpenEntry: (FfiShareHistoryEntry) -> Unit = {},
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
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding(),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.android_settings_share_history),
                        style = type.titleMd,
                        color = colors.textPrimary,
                    )
                    IconButton(
                        onClick = onRefresh,
                        enabled = !historyState.isLoading,
                        modifier = Modifier.size(48.dp),
                    ) {
                        if (historyState.isLoading) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp),
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Filled.Refresh,
                                contentDescription = stringResource(R.string.android_share_refresh_history_cd),
                                tint = colors.textSecondary,
                            )
                        }
                    }
                }

                // Direction filter pills: All / Received / Sent
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    val tabs = listOf(
                        FfiShareDirection.ALL to stringResource(R.string.android_search_filter_all),
                        FfiShareDirection.INCOMING to stringResource(R.string.android_share_dir_received),
                        FfiShareDirection.OUTGOING to stringResource(R.string.android_share_dir_sent),
                    )
                    tabs.forEach { (dir, label) ->
                        val selected = historyState.direction == dir
                        Surface(
                            onClick = { onSelectDirection(dir) },
                            color = if (selected) colors.leafSurface else colors.surface,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(
                                1.dp,
                                if (selected) colors.leafText.copy(alpha = 0.5f) else colors.borderSubtle,
                            ),
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp),
                        ) {
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            ) {
                                Text(
                                    text = label,
                                    style = type.bodySm,
                                    color = if (selected) colors.leafText else colors.textSecondary,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                }

                HorizontalDivider(color = colors.borderSubtle)

                when {
                    historyState.isLoading && historyState.entries.isEmpty() -> {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 28.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(Modifier.width(10.dp))
                            Text(
                                text = stringResource(R.string.android_share_loading_history),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }

                    historyState.error != null -> {
                        Surface(
                            color = colors.crimsonSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Text(
                                    text = historyState.error,
                                    style = type.bodySm,
                                    color = colors.crimsonText,
                                )
                                OutlinedButton(
                                    onClick = onRefresh,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
                                    modifier = Modifier.heightIn(min = 48.dp),
                                ) {
                                    Text(
                                        text = stringResource(R.string.android_common_retry),
                                        style = type.bodySm,
                                        color = colors.textPrimary,
                                    )
                                }
                            }
                        }
                    }

                    historyState.entries.isEmpty() -> {
                        val emptyText = stringResource(
                            when (historyState.direction) {
                                FfiShareDirection.ALL -> R.string.android_share_empty_all
                                FfiShareDirection.INCOMING -> R.string.android_share_empty_received
                                FfiShareDirection.OUTGOING -> R.string.android_share_empty_sent
                            },
                        )
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                text = emptyText,
                                style = type.bodySm,
                                color = colors.textSecondary,
                                modifier = Modifier.padding(16.dp),
                            )
                        }
                    }

                    else -> {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 420.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            items(historyState.entries, key = { "sh_${it.id}" }) { entry ->
                                ShareHistoryCard(
                                    entry = entry,
                                    direction = historyState.direction,
                                    currentUsername = currentUsername,
                                    onOpen = { onOpenEntry(entry) },
                                )
                            }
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
private fun ShareHistoryCard(
    entry: FfiShareHistoryEntry,
    direction: FfiShareDirection,
    currentUsername: String,
    onOpen: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val (badgeText, badgeBg, badgeFg) = resolveHistoryBadge(
        entry = entry,
        direction = direction,
        currentUsername = currentUsername,
        sentBg = colors.leafSurface,
        sentFg = colors.leafText,
        receivedBg = colors.accentSurface,
        receivedFg = colors.accentText,
        migratedBg = colors.goldSurface,
        migratedFg = colors.gold,
    )
    val timestampLabel = remember(entry.createdAt) { formatShareTimestamp(entry.createdAt) }
    val isMigration = remember(entry.origin) {
        val originLower = entry.origin.trim().lowercase(Locale.ROOT)
        originLower == "migration" || originLower == "migrated"
    }
    val canOpen = !isMigration && entry.batchId.isNotBlank()
    val subtitle = remember(entry.artist, entry.album) {
        listOf(entry.artist.trim(), entry.album.trim())
            .filter { it.isNotEmpty() }
            .joinToString(" · ")
    }

    val cardContent: @Composable () -> Unit = {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    modifier = Modifier.weight(1f),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Surface(
                        color = badgeBg,
                        shape = SoulbeetShapes.full,
                        modifier = Modifier.weight(1f, fill = false),
                    ) {
                        Text(
                            text = badgeText,
                            style = type.monoXs,
                            color = badgeFg,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                        )
                    }
                }

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    if (entry.linkMode.isNotBlank()) {
                        Surface(
                            color = colors.surfaceHigh,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                        ) {
                            Text(
                                text = formatShareLinkMode(entry.linkMode),
                                style = type.monoXs,
                                color = colors.textSecondary,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                            )
                        }
                    }
                    if (canOpen) {
                        Icon(
                            imageVector = Icons.Filled.ChevronRight,
                            contentDescription = stringResource(R.string.android_share_preview_cd),
                            tint = colors.textMuted,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }

            Text(
                text = entry.title.ifBlank { stringResource(R.string.android_common_untitled_track) },
                style = type.body,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )

            if (subtitle.isNotEmpty()) {
                Text(
                    text = subtitle,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            if (isMigration) {
                Text(
                    text = stringResource(R.string.android_share_migrated_note),
                    style = type.bodySm,
                    color = colors.textMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            if (timestampLabel.isNotBlank()) {
                Text(
                    text = timestampLabel,
                    style = type.monoXs,
                    color = colors.textMuted,
                    maxLines = 1,
                )
            }
        }
    }

    if (canOpen) {
        Surface(
            onClick = onOpen,
            color = colors.surface,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderSubtle),
            modifier = Modifier.fillMaxWidth(),
            content = cardContent,
        )
    } else {
        Surface(
            color = colors.surface,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderSubtle),
            modifier = Modifier.fillMaxWidth(),
            content = cardContent,
        )
    }
}

@Composable
private fun resolveHistoryBadge(
    entry: FfiShareHistoryEntry,
    direction: FfiShareDirection,
    currentUsername: String,
    sentBg: Color,
    sentFg: Color,
    receivedBg: Color,
    receivedFg: Color,
    migratedBg: Color,
    migratedFg: Color,
): Triple<String, Color, Color> {
    val originLower = entry.origin.trim().lowercase(Locale.ROOT)
    if (originLower == "migration" || originLower == "migrated") {
        return Triple(stringResource(R.string.android_share_badge_migrated), migratedBg, migratedFg)
    }
    return when (direction) {
        FfiShareDirection.OUTGOING -> Triple(
            stringResource(R.string.android_share_sent_to, entry.recipientUsername),
            sentBg,
            sentFg,
        )
        FfiShareDirection.INCOMING -> Triple(
            stringResource(R.string.android_share_from_user, entry.senderUsername),
            receivedBg,
            receivedFg,
        )
        FfiShareDirection.ALL -> {
            val current = currentUsername.trim()
            when {
                current.isNotEmpty() && entry.senderUsername.equals(current, ignoreCase = true) ->
                    Triple(stringResource(R.string.android_share_sent_to, entry.recipientUsername), sentBg, sentFg)
                current.isNotEmpty() && entry.recipientUsername.equals(current, ignoreCase = true) ->
                    Triple(stringResource(R.string.android_share_from_user, entry.senderUsername), receivedBg, receivedFg)
                else ->
                    Triple("${entry.senderUsername} -> ${entry.recipientUsername}", sentBg, sentFg)
            }
        }
    }
}

@Composable
internal fun ForegroundShareBannerCard(
    banner: ForegroundShareBannerUi,
    onOpen: () -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        onClick = onOpen,
        color = colors.surfaceHigh,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.5f)),
        shadowElevation = 8.dp,
        modifier = Modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .padding(horizontal = 12.dp, vertical = 8.dp),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 12.dp, end = 4.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(36.dp)
                    .clip(CircleShape)
                    .background(colors.leafSurface),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Notifications,
                    contentDescription = null,
                    tint = colors.leafText,
                    modifier = Modifier.size(18.dp),
                )
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = banner.title,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = banner.body,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Surface(
                color = colors.leafSurface,
                shape = SoulbeetShapes.full,
            ) {
                Text(
                    text = stringResource(R.string.android_common_view),
                    style = type.monoXs,
                    color = colors.leafText,
                    maxLines = 1,
                    softWrap = false,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                )
            }
            IconButton(
                onClick = onDismiss,
                modifier = Modifier.size(48.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Close,
                    contentDescription = stringResource(R.string.android_share_dismiss_banner_cd),
                    tint = colors.textMuted,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun NotificationsInboxSheet(
    inboxState: NotificationsInboxUiState,
    unreadCount: Int,
    artAuthority: String,
    notice: UiNotice?,
    onDismissNotice: () -> Unit,
    onDismiss: () -> Unit,
    onRefresh: () -> Unit,
    onMarkAllRead: () -> Unit,
    onOpenNotification: (FfiUserNotification) -> Unit,
    onDismissNotification: (String) -> Unit,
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
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding(),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.android_topbar_notifications_cd),
                        style = type.titleMd,
                        color = colors.textPrimary,
                        modifier = Modifier.weight(1f),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        if (unreadCount > 0) {
                            TextButton(
                                onClick = onMarkAllRead,
                                modifier = Modifier.heightIn(min = 48.dp),
                            ) {
                                Text(
                                    text = stringResource(R.string.android_share_mark_all_read),
                                    style = type.bodySm,
                                    color = colors.leafText,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                        IconButton(
                            onClick = onRefresh,
                            enabled = !inboxState.isLoading,
                            modifier = Modifier.size(48.dp),
                        ) {
                            if (inboxState.isLoading) {
                                CircularProgressIndicator(
                                    color = colors.leafSolid,
                                    strokeWidth = 2.dp,
                                    modifier = Modifier.size(18.dp),
                                )
                            } else {
                                Icon(
                                    imageVector = Icons.Filled.Refresh,
                                    contentDescription = stringResource(R.string.android_share_refresh_notifs_cd),
                                    tint = colors.textSecondary,
                                )
                            }
                        }
                    }
                }

                HorizontalDivider(color = colors.borderSubtle)

                when {
                    inboxState.isLoading && inboxState.items.isEmpty() -> {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 28.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(Modifier.width(10.dp))
                            Text(
                                text = stringResource(R.string.android_share_checking_shared),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }

                    inboxState.error != null && inboxState.items.isEmpty() -> {
                        Surface(
                            color = colors.crimsonSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Text(
                                    text = inboxState.error,
                                    style = type.bodySm,
                                    color = colors.crimsonText,
                                )
                                OutlinedButton(
                                    onClick = onRefresh,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
                                    modifier = Modifier.heightIn(min = 48.dp),
                                ) {
                                    Text(
                                        text = stringResource(R.string.android_common_retry),
                                        style = type.bodySm,
                                        color = colors.textPrimary,
                                    )
                                }
                            }
                        }
                    }

                    inboxState.items.isEmpty() -> {
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 28.dp, horizontal = 16.dp),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.NotificationsNone,
                                    contentDescription = null,
                                    tint = colors.textMuted,
                                    modifier = Modifier.size(28.dp),
                                )
                                Text(
                                    text = stringResource(R.string.android_common_all_caught_up),
                                    style = type.body,
                                    color = colors.textPrimary,
                                )
                                Text(
                                    text = stringResource(R.string.android_share_inbox_empty_body),
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                    textAlign = TextAlign.Center,
                                )
                            }
                        }
                    }

                    else -> {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 460.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            items(inboxState.items, key = { "notif_${it.id}" }) { item ->
                                NotificationInboxCard(
                                    notification = item,
                                    artAuthority = artAuthority,
                                    onOpen = { onOpenNotification(item) },
                                    onDismiss = { onDismissNotification(item.id) },
                                )
                            }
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
private fun NotificationInboxCard(
    notification: FfiUserNotification,
    artAuthority: String,
    onOpen: () -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isUnread = notification.readAt == null
    val timestampLabel = remember(notification.createdAt) { formatShareTimestamp(notification.createdAt) }
    val payload = notification.sharePayload

    Surface(
        onClick = onOpen,
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(
            1.dp,
            if (isUnread) colors.leafText.copy(alpha = 0.5f) else colors.borderSubtle,
        ),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 12.dp, end = 4.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(
                modifier = Modifier.size(8.dp),
                contentAlignment = Alignment.Center,
            ) {
                if (isUnread) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(colors.leafGlow),
                    )
                }
            }
            TrackArtwork(
                coverArtId = payload?.coverArtId,
                artAuthority = artAuthority,
                fallbackTitle = payload?.leadTitle?.ifBlank { notification.title } ?: notification.title,
                size = 44.dp,
                shape = SoulbeetShapes.xs,
                fallbackKind = if (payload?.isAlbum == true) {
                    ArtworkFallbackKind.ALBUM
                } else {
                    ArtworkFallbackKind.TRACK
                },
            )
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = notification.title,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = notification.body,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (timestampLabel.isNotBlank()) {
                    Text(
                        text = timestampLabel,
                        style = type.monoXs,
                        color = colors.textMuted,
                        maxLines = 1,
                    )
                }
            }
            IconButton(
                onClick = onDismiss,
                modifier = Modifier.size(48.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Close,
                    contentDescription = stringResource(R.string.android_share_dismiss_notif_cd),
                    tint = colors.textMuted,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SharedBatchSheet(
    sharedState: SharedBatchUiState,
    artAuthority: String,
    notice: UiNotice?,
    onDismissNotice: () -> Unit,
    onDismiss: () -> Unit,
    onRefresh: () -> Unit,
    onPlayAll: () -> Unit,
    onPlayNextAll: () -> Unit,
    onAddAllToQueue: () -> Unit,
    onOpenAlbum: () -> Unit,
    onPlayTrack: (FfiShareBatchTrack) -> Unit,
    onPlayTrackNext: (FfiShareBatchTrack) -> Unit,
    onAddTrackToQueue: (FfiShareBatchTrack) -> Unit,
    onAddToPlaylist: (FfiShareBatchTrack) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val detail = sharedState.detail
    val maxSheetHeight = (LocalConfiguration.current.screenHeightDp * 0.88f).dp

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = maxSheetHeight)
                .navigationBarsPadding()
                .imePadding(),
        ) {
            InlineSheetNotice(notice, onDismissNotice)
            val scrolling = if (detail == null) Modifier.verticalScroll(rememberScrollState()) else Modifier
            Column(
                modifier = scrolling
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 20.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                when {
                    sharedState.isLoading && detail == null -> {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 32.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(Modifier.width(10.dp))
                            Text(
                                text = stringResource(R.string.android_share_loading_shared),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }

                    detail != null -> {
                        SharedBatchDetailContent(
                            detail = detail,
                            isHydratingAction = sharedState.isHydratingAction,
                            indexingPollActive = sharedState.indexingPollActive,
                            artAuthority = artAuthority,
                            onDismiss = onDismiss,
                            onRefresh = onRefresh,
                            onPlayAll = onPlayAll,
                            onPlayNextAll = onPlayNextAll,
                            onAddAllToQueue = onAddAllToQueue,
                            onOpenAlbum = onOpenAlbum,
                            onPlayTrack = onPlayTrack,
                            onPlayTrackNext = onPlayTrackNext,
                            onAddTrackToQueue = onAddTrackToQueue,
                            onAddToPlaylist = onAddToPlaylist,
                        )
                    }

                    sharedState.offlineFallback != null -> {
                        val fallback = sharedState.offlineFallback
                        val cachedTrack = sharedState.offlineCachedTrack
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            Text(
                                text = if (fallback.senderUsername.isNotBlank()) {
                                    stringResource(R.string.android_share_shared_by, fallback.senderUsername)
                                } else {
                                    stringResource(R.string.android_notif_channel_shared_music)
                                },
                                style = type.monoXs,
                                color = colors.leafText,
                            )
                            Text(
                                text = fallback.leadTitle ?: fallback.title.ifBlank { stringResource(R.string.android_notif_channel_shared_music) },
                                style = type.titleMd,
                                color = colors.textPrimary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val fallbackSubtitle = listOfNotNull(
                                fallback.leadArtist,
                                fallback.leadAlbum,
                            ).joinToString(" · ").ifBlank { fallback.body }
                            if (fallbackSubtitle.isNotBlank()) {
                                Text(
                                    text = fallbackSubtitle,
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            HorizontalDivider(color = colors.borderSubtle)
                            if (cachedTrack != null) {
                                Text(
                                    text = stringResource(R.string.android_share_available_offline),
                                    style = type.bodySm,
                                    color = colors.leafText,
                                )
                                SharedBatchBulkActionBar(
                                    primaryLabel = stringResource(R.string.android_common_play_now),
                                    enabled = true,
                                    isHydrating = sharedState.isHydratingAction,
                                    showOpenAlbum = false,
                                    onPlayAll = onPlayAll,
                                    onPlayNextAll = onPlayNextAll,
                                    onAddAllToQueue = onAddAllToQueue,
                                    onOpenAlbum = onOpenAlbum,
                                )
                            } else {
                                Surface(
                                    color = colors.surface,
                                    shape = SoulbeetShapes.md,
                                    border = BorderStroke(1.dp, colors.borderSubtle),
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Text(
                                        text = stringResource(R.string.android_share_connect_to_view),
                                        style = type.bodySm,
                                        color = colors.textSecondary,
                                        modifier = Modifier.padding(14.dp),
                                    )
                                }
                                OutlinedButton(
                                    onClick = onDismiss,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.borderDefault),
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = 48.dp),
                                ) {
                                    Text(text = stringResource(R.string.android_common_close), style = type.body, color = colors.textPrimary)
                                }
                            }
                        }
                    }

                    else -> {
                        val errorText = sharedState.error ?: stringResource(R.string.android_share_load_error)
                        Surface(
                            color = if (sharedState.isNotFound) colors.surface else colors.crimsonSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(
                                1.dp,
                                if (sharedState.isNotFound) colors.borderSubtle else colors.crimsonText.copy(alpha = 0.35f),
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(16.dp),
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Text(
                                    text = errorText,
                                    style = type.body,
                                    color = if (sharedState.isNotFound) colors.textPrimary else colors.crimsonText,
                                )
                                if (sharedState.isNotFound) {
                                    OutlinedButton(
                                        onClick = onDismiss,
                                        shape = SoulbeetShapes.full,
                                        border = BorderStroke(1.dp, colors.borderDefault),
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .heightIn(min = 48.dp),
                                    ) {
                                        Text(text = stringResource(R.string.android_common_close), style = type.body, color = colors.textPrimary)
                                    }
                                } else {
                                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        OutlinedButton(
                                            onClick = onRefresh,
                                            shape = SoulbeetShapes.full,
                                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
                                            modifier = Modifier
                                                .weight(1f)
                                                .heightIn(min = 48.dp),
                                        ) {
                                            Text(text = stringResource(R.string.android_common_retry), style = type.bodySm, color = colors.textPrimary)
                                        }
                                        OutlinedButton(
                                            onClick = onDismiss,
                                            shape = SoulbeetShapes.full,
                                            border = BorderStroke(1.dp, colors.borderDefault),
                                            modifier = Modifier
                                                .weight(1f)
                                                .heightIn(min = 48.dp),
                                        ) {
                                            Text(text = stringResource(R.string.android_common_close), style = type.bodySm, color = colors.textSecondary)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SharedBatchDetailContent(
    detail: FfiShareBatchDetail,
    isHydratingAction: Boolean,
    indexingPollActive: Boolean,
    artAuthority: String,
    onDismiss: () -> Unit,
    onRefresh: () -> Unit,
    onPlayAll: () -> Unit,
    onPlayNextAll: () -> Unit,
    onAddAllToQueue: () -> Unit,
    onOpenAlbum: () -> Unit,
    onPlayTrack: (FfiShareBatchTrack) -> Unit,
    onPlayTrackNext: (FfiShareBatchTrack) -> Unit,
    onAddTrackToQueue: (FfiShareBatchTrack) -> Unit,
    onAddToPlaylist: (FfiShareBatchTrack) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val readyTracks = remember(detail.tracks) {
        detail.tracks.filter { it.status == FfiShareBatchTrackStatus.READY && !it.songId.isNullOrBlank() }
    }
    val hasAlbumLink = remember(detail) {
        !detail.albumId.isNullOrBlank() || detail.tracks.any { !it.albumId.isNullOrBlank() }
    }
    val showTrackList = detail.isAlbum || detail.tracks.size > 1 ||
        detail.tracks.singleOrNull()?.status == FfiShareBatchTrackStatus.REMOVED
    val single = readyTracks.singleOrNull()?.takeUnless { showTrackList }
    val primaryLabel = when {
        readyTracks.size <= 1 -> stringResource(R.string.android_common_play_now)
        detail.alreadyOwnedCount > 0u -> pluralStringResource(
            R.plurals.android_plural_play_new_tracks,
            readyTracks.size,
            readyTracks.size,
        )
        else -> stringResource(R.string.android_common_play_all)
    }

    LazyColumn(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                SharedBatchHeader(detail, artAuthority, indexingPollActive, onRefresh)
                HorizontalDivider(color = colors.borderSubtle)
                if (readyTracks.isEmpty() && detail.indexingCount == 0u) {
                    OutlinedButton(
                        onClick = onDismiss,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 12.dp),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_common_close),
                            style = type.body,
                            color = colors.textPrimary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                } else {
                    SharedBatchBulkActionBar(
                        primaryLabel = primaryLabel,
                        enabled = readyTracks.isNotEmpty() && !isHydratingAction,
                        isHydrating = isHydratingAction,
                        showOpenAlbum = hasAlbumLink,
                        onPlayAll = onPlayAll,
                        onPlayNextAll = onPlayNextAll,
                        onAddAllToQueue = onAddAllToQueue,
                        onOpenAlbum = onOpenAlbum,
                        onAddToPlaylist = single?.let { track -> { onAddToPlaylist(track) } },
                    )
                }
            }
        }
        if (showTrackList) {
            items(detail.tracks, key = { "sbt_${it.shareId}" }) { track ->
                SharedBatchTrackRow(
                    track = track,
                    enabled = !isHydratingAction,
                    onPlay = { onPlayTrack(track) },
                    onPlayNext = { onPlayTrackNext(track) },
                    onAddToQueue = { onAddTrackToQueue(track) },
                    onAddToPlaylist = { onAddToPlaylist(track) },
                )
            }
        }
    }
}

@Composable
private fun SharedBatchHeader(
    detail: FfiShareBatchDetail,
    artAuthority: String,
    indexingPollActive: Boolean,
    onRefresh: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val someoneLabel = stringResource(R.string.android_share_someone)
    val householdLabel = stringResource(R.string.android_share_your_household)
    val eyebrow = if (detail.isRecipient) {
        stringResource(R.string.android_share_shared_by, detail.senderUsername.ifBlank { someoneLabel })
    } else {
        val recipients = detail.recipientUsernames
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .joinToString(", ")
            .ifBlank { householdLabel }
        stringResource(R.string.android_share_shared_with, recipients)
    }
    val heading = run {
        val albumTitle = detail.albumName?.trim()?.takeIf { it.isNotEmpty() }
        when {
            detail.isAlbum && albumTitle != null -> albumTitle
            detail.tracks.size == 1 -> detail.tracks.first().title.ifBlank { stringResource(R.string.android_share_single_track_title) }
            else -> pluralStringResource(R.plurals.android_plural_shared_tracks_title, detail.tracks.size, detail.tracks.size)
        }
    }
    val leadArtist = remember(detail) {
        detail.tracks.firstOrNull()?.artist?.trim().orEmpty()
    }
    val timestampLabel = remember(detail.createdAt) { formatShareTimestamp(detail.createdAt) }
    val albumTrackCountText = if (detail.isAlbum && detail.tracks.isNotEmpty()) {
        pluralStringResource(R.plurals.android_plural_tracks, detail.tracks.size, detail.tracks.size)
    } else {
        null
    }
    val subtitle = remember(detail, leadArtist, timestampLabel, albumTrackCountText) {
        buildList {
            if (leadArtist.isNotBlank()) add(leadArtist)
            if (albumTrackCountText != null) {
                add(albumTrackCountText)
            } else if (!detail.isAlbum && detail.tracks.size == 1) {
                detail.tracks.first().album.trim().takeIf { it.isNotEmpty() }?.let { add(it) }
            }
            if (timestampLabel.isNotBlank()) add(timestampLabel)
        }.joinToString(" · ")
    }

    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        TrackArtwork(
            coverArtId = detail.coverArtId ?: detail.tracks.firstNotNullOfOrNull { it.coverArtId },
            artAuthority = artAuthority,
            fallbackTitle = heading,
            size = 56.dp,
            shape = SoulbeetShapes.sm,
            fallbackKind = if (detail.isAlbum) ArtworkFallbackKind.ALBUM else ArtworkFallbackKind.TRACK,
        )
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Text(
                text = eyebrow,
                style = type.monoXs,
                color = colors.leafText,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = heading,
                style = type.titleMd,
                color = colors.textPrimary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (subtitle.isNotBlank()) {
                Text(
                    text = subtitle,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }

    if (detail.alreadyOwnedCount > 0u) {
        val count = detail.alreadyOwnedCount.toInt()
        Surface(
            color = colors.surface,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderSubtle),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(
                text = pluralStringResource(R.plurals.android_plural_already_in_library, count, count),
                style = type.bodySm,
                color = colors.textSecondary,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            )
        }
    }

    if (detail.indexingCount > 0u) {
        Surface(
            color = colors.goldSurface,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.4f)),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (indexingPollActive) {
                    CircularProgressIndicator(
                        color = colors.gold,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(16.dp),
                    )
                }
                Text(
                    text = stringResource(R.string.android_share_finishing_library),
                    style = type.bodySm,
                    color = colors.gold,
                    modifier = Modifier.weight(1f),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                TextButton(
                    onClick = onRefresh,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_common_refresh),
                        style = type.bodySm,
                        color = colors.gold,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
    }
}

@Composable
private fun SharedBatchTrackRow(
    track: FfiShareBatchTrack,
    enabled: Boolean,
    onPlay: () -> Unit,
    onPlayNext: () -> Unit,
    onAddToQueue: () -> Unit,
    onAddToPlaylist: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var menuExpanded by remember(track.shareId) { mutableStateOf(false) }
    val isReady = track.status == FfiShareBatchTrackStatus.READY && !track.songId.isNullOrBlank()
    val durationText = remember(track.durationS) {
        track.durationS?.toLong()?.takeIf { it > 0L }?.let { FormattingUtils.formatDurationSecs(it) }
    }
    val metaLine = remember(track.artist, track.album, durationText) {
        buildList {
            track.artist.trim().takeIf { it.isNotEmpty() }?.let { add(it) }
            if (durationText != null) add(durationText)
        }.joinToString(" · ")
    }

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = track.title.ifBlank { stringResource(R.string.android_common_untitled_track) },
                    style = type.body,
                    color = if (track.status == FfiShareBatchTrackStatus.REMOVED) {
                        colors.textMuted
                    } else {
                        colors.textPrimary
                    },
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (track.status == FfiShareBatchTrackStatus.REMOVED) {
                    Text(
                        text = stringResource(R.string.android_share_no_longer_in_lib),
                        style = type.bodySm,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                } else if (track.status == FfiShareBatchTrackStatus.INDEXING) {
                    Text(
                        text = stringResource(R.string.android_share_finishing_library),
                        style = type.bodySm,
                        color = colors.gold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                } else if (metaLine.isNotBlank()) {
                    Text(
                        text = metaLine,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            if (isReady) {
                IconButton(
                    onClick = onPlay,
                    enabled = enabled,
                    modifier = Modifier.size(48.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.PlayArrow,
                        contentDescription = stringResource(R.string.android_common_play_item_cd, track.title),
                        tint = colors.leafText,
                    )
                }
                Box {
                    IconButton(
                        onClick = { menuExpanded = true },
                        enabled = enabled,
                        modifier = Modifier.size(48.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.MoreVert,
                            contentDescription = stringResource(R.string.android_common_more_options_item_cd, track.title),
                            tint = colors.textSecondary,
                        )
                    }
                    DropdownMenu(
                        expanded = menuExpanded,
                        onDismissRequest = { menuExpanded = false },
                        containerColor = colors.surfaceHigh,
                    ) {
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.android_common_play_next), style = type.bodySm, color = colors.textPrimary) },
                            leadingIcon = {
                                Icon(
                                    imageVector = Icons.Filled.QueuePlayNext,
                                    contentDescription = null,
                                    tint = colors.textSecondary,
                                    modifier = Modifier.size(18.dp),
                                )
                            },
                            onClick = {
                                menuExpanded = false
                                onPlayNext()
                            },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.android_common_add_to_queue), style = type.bodySm, color = colors.textPrimary) },
                            leadingIcon = {
                                Icon(
                                    imageVector = Icons.AutoMirrored.Filled.QueueMusic,
                                    contentDescription = null,
                                    tint = colors.textSecondary,
                                    modifier = Modifier.size(18.dp),
                                )
                            },
                            onClick = {
                                menuExpanded = false
                                onAddToQueue()
                            },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.android_common_add_to_playlist), style = type.bodySm, color = colors.textPrimary) },
                            leadingIcon = {
                                Icon(
                                    imageVector = Icons.AutoMirrored.Filled.PlaylistAdd,
                                    contentDescription = null,
                                    tint = colors.leafText,
                                    modifier = Modifier.size(18.dp),
                                )
                            },
                            onClick = {
                                menuExpanded = false
                                onAddToPlaylist()
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SharedBatchBulkActionBar(
    primaryLabel: String,
    enabled: Boolean,
    isHydrating: Boolean,
    showOpenAlbum: Boolean,
    onPlayAll: () -> Unit,
    onPlayNextAll: () -> Unit,
    onAddAllToQueue: () -> Unit,
    onOpenAlbum: () -> Unit,
    onAddToPlaylist: (() -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Button(
            onClick = onPlayAll,
            enabled = enabled,
            shape = SoulbeetShapes.full,
            colors = ButtonDefaults.buttonColors(
                containerColor = colors.leafSolid,
                contentColor = colors.leafInk,
                disabledContainerColor = colors.surface,
                disabledContentColor = colors.textDisabled,
            ),
            contentPadding = PaddingValues(horizontal = 20.dp, vertical = 12.dp),
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp),
        ) {
            if (isHydrating) {
                CircularProgressIndicator(
                    color = colors.leafInk,
                    strokeWidth = 2.dp,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(Modifier.width(8.dp))
                Text(text = stringResource(R.string.android_common_preparing), style = type.body)
            } else {
                Icon(
                    imageVector = Icons.Filled.PlayArrow,
                    contentDescription = null,
                    modifier = Modifier.size(20.dp),
                )
                Spacer(Modifier.width(6.dp))
                Text(text = primaryLabel, style = type.body, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }

        EqualWidthActions(fillWidth = true) {
            SharedSongAction(
                label = stringResource(R.string.android_common_play_next),
                icon = Icons.Filled.QueuePlayNext,
                enabled = enabled,
                onClick = onPlayNextAll,
            )
            SharedSongAction(
                label = stringResource(R.string.android_common_add_to_queue),
                icon = Icons.AutoMirrored.Filled.QueueMusic,
                enabled = enabled,
                onClick = onAddAllToQueue,
            )
        }

        if (onAddToPlaylist != null) {
            SharedSongAction(
                label = stringResource(R.string.android_common_add_to_playlist),
                icon = Icons.AutoMirrored.Filled.PlaylistAdd,
                enabled = enabled,
                onClick = onAddToPlaylist,
                modifier = Modifier.fillMaxWidth(),
                iconTint = colors.leafText,
            )
        }

        if (showOpenAlbum) {
            TextButton(
                onClick = onOpenAlbum,
                enabled = !isHydrating,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Album,
                    contentDescription = null,
                    tint = colors.accentText,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(Modifier.width(6.dp))
                Text(
                    text = stringResource(R.string.android_share_open_album),
                    style = type.bodySm,
                    color = colors.accentText,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}

@Composable
private fun SharedSongAction(
    label: String,
    icon: ImageVector,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    iconTint: Color = LocalSoulbeetColors.current.textPrimary,
) {
    val colors = LocalSoulbeetColors.current
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, if (enabled) colors.borderDefault else colors.borderSubtle),
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
        modifier = modifier.heightIn(min = 48.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = if (enabled) iconTint else colors.textDisabled,
            modifier = Modifier.size(18.dp),
        )
        Spacer(Modifier.width(6.dp))
        Text(
            text = label,
            style = LocalSoulbeetTypography.current.bodySm,
            color = if (enabled) colors.textPrimary else colors.textDisabled,
            textAlign = TextAlign.Center,
        )
    }
}
