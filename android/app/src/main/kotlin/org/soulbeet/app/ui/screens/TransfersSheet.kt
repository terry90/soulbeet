package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.Icons
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.SheetContent
import org.soulbeet.app.UiNotice
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchCandidate
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiTransferDetails
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSection

/** One word, with smaller letters where large ones would break it. */
@Composable
private fun SheetTitle(title: String) = BoxWithConstraints {
    val style = LocalSoulbeetTypography.current.titleLg
    val width = rememberTextMeasurer().measure(title, style, softWrap = false).size.width + 1f
    val size = with(LocalDensity.current) {
        (style.fontSize.toPx() * minOf(1f, constraints.maxWidth / width)).toSp()
    }
    Text(text = title, style = style.copy(fontSize = size), color = LocalSoulbeetColors.current.textPrimary)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TransfersSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onStopTransfers: (items: List<FfiTransferItem>) -> Unit,
    onClearHistory: (items: List<String>) -> Unit,
    onDismissTransfers: (items: List<String>) -> Unit,
    onReviewDiscard: (itemKey: String, title: String) -> Unit,
    onCheckDiscardAgain: () -> Unit,
    onConfirmDiscard: () -> Unit,
    onCloseDiscardReview: () -> Unit,
    onFindMatches: (item: String) -> Unit,
    onCloseMatchPicker: () -> Unit,
    onResolveImportChoice: (item: String, choice: FfiImportChoice) -> Unit,
    onCheckLibrary: (items: List<String>) -> Unit,
    onDiagnose: suspend (jobId: String) -> Result<FfiDiagnosis>,
    onReconnect: () -> Unit = {},
    notice: UiNotice? = state.notice,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val snapshot = state.transferSnapshot
    val isConnecting = !state.config.offlineOnly &&
        state.isConnectingTransfersWs &&
        snapshot?.connected != true
    val isDisconnected = !state.config.offlineOnly &&
        !isConnecting &&
        snapshot?.connected != true
    val groups = snapshot?.groups.orEmpty()
    val open = groups.filter { it.section != FfiTransferSection.COMPLETED }

    // Kept here, as the list goes while the connection is down.
    var openAlbums by rememberSaveable { mutableStateOf(emptySet<String>()) }

    // They stay, as they were last known, until they are closed. After a rotation only a download
    // that is still listed is known, and one that comes back later opens nothing by itself.
    var detailedId by rememberSaveable { mutableStateOf<String?>(null) }
    var lastDetailed by remember { mutableStateOf<Detailed?>(null) }
    val detailed = detailedId?.let { id -> groups.detailsOf(id) ?: lastDetailed?.takeIf { it.id == id } }
    SideEffect {
        lastDetailed = detailed
        if (detailed == null) detailedId = null
    }

    // A discarded import leaves the list with the button that opened its review.
    var reviewed by remember { mutableIntStateOf(-1) }
    var focusNext by remember { mutableIntStateOf(-1) }
    val reviewedItem = state.discardReview?.item
    LaunchedEffect(reviewedItem) {
        if (reviewedItem != null) {
            reviewed = open.indexOfFirst { it.keptItem == reviewedItem }
        } else if (reviewed >= 0) {
            focusNext = reviewed.coerceAtMost(open.lastIndex)
            reviewed = -1
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        SheetContent {
            val ground = rememberPressGround()
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .onGloballyPositioned { ground.content = it }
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
                        SheetTitle(stringResource(R.string.android_transfers_title))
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

                    // The cross, not its target, ends where the cards do.
                    IconButton(
                        onClick = onDismiss,
                        modifier = Modifier
                            .offset(x = 17.dp)
                            .heldAfterMoves(rememberHold(ground = ground))
                            .size(48.dp),
                    ) {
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

                    else -> CompositionLocalProvider(LocalPressGround provides ground) {
                        TransferList(
                            groups = groups,
                            state = TransferListState(
                                matchPicker = state.matchPickerState,
                                stopping = state.stoppingTransfers,
                                refusals = state.transferRefusals,
                                openAlbums = openAlbums,
                            ),
                            focusNext = focusNext,
                            onFocused = { focusNext = -1 },
                            actions = TransferListActions(
                                stop = onStopTransfers,
                                clearHistory = { onClearHistory(snapshot?.history.orEmpty()) },
                                remove = onDismissTransfers,
                                reviewDiscard = onReviewDiscard,
                                findMatches = onFindMatches,
                                closeMatches = onCloseMatchPicker,
                                import = onResolveImportChoice,
                                checkLibrary = onCheckLibrary,
                                showDetails = { detailedId = it },
                                showSongs = { id, show -> openAlbums = if (show) openAlbums + id else openAlbums - id },
                            ),
                        )
                    }
                }
            }
        }
    }

    detailed?.let {
        TransferDetailsDialog(it.title, it.details, it.lossyService, onDiagnose, onClose = { detailedId = null })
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

private data class Detailed(
    val id: String,
    val title: String,
    val details: FfiTransferDetails,
    val lossyService: String?,
)

/** Of a group, or of a song in one by its item. */
private fun List<FfiTransferGroup>.detailsOf(id: String): Detailed? =
    find { it.groupId == id }?.let { Detailed(id, it.title, it.details, it.lossyService) }
        ?: asSequence().flatMap { group -> group.items.map { group to it } }.find { (_, song) -> song.item == id }
            ?.let { (group, song) -> song.details?.let { Detailed(id, song.title, it, group.lossyService) } }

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
internal fun MatchPickerSection(
    choices: FfiMatchChoices,
    busy: Boolean,
    /** Why the last choice was refused. */
    refusal: String?,
    isOld: Boolean,
    onChoose: (FfiImportChoice) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var mbQuery by rememberSaveable { mutableStateOf("") }
    // The release tried last. The reason stands under it, as the list can be longer than the screen.
    var tried by rememberSaveable { mutableStateOf<String?>(null) }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column {
            Text(stringResource(R.string.android_transfers_match_picker), style = type.body, color = colors.textPrimary)
            Text(
                text = stringResource(R.string.android_transfers_match_picker_sub),
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }

        if (choices.candidates.isEmpty()) {
            Text(
                text = stringResource(R.string.android_transfers_no_auto_matches),
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }
        choices.candidates.take(5).forEach { cand ->
            MatchCandidateRow(
                candidate = cand,
                enabled = !busy,
                onSelect = {
                    tried = cand.id
                    onChoose(FfiImportChoice.Candidate(dataSource = cand.dataSource, id = cand.id))
                },
            )
            if (refusal != null && tried == cand.id) TransferReason(refusal, isOld)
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
                        tried = null
                        onChoose(FfiImportChoice.MusicBrainz(query = trimmed))
                    }
                },
                enabled = !busy && mbQuery.trim().isNotEmpty(),
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.5f)),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
                modifier = Modifier.heldAfterMoves(rememberHold()).heightIn(min = 48.dp),
            ) {
                Text(stringResource(R.string.android_common_apply), style = type.bodySm, color = colors.accentText)
            }
        }
        if (refusal != null && tried == null) TransferReason(refusal, isOld)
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
                    modifier = Modifier.heldAfterMoves(rememberHold(does = candidate.id)).heightIn(min = 38.dp),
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
