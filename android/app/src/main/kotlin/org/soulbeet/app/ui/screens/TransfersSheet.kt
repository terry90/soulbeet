package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.Icons
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.LibraryImportActions
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.components.SheetContent
import org.soulbeet.app.UiNotice
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiTransferDetails
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSection

/** One word, with smaller letters where large ones would break it. */
@Composable
private fun SheetTitle(title: String, modifier: Modifier) = BoxWithConstraints {
    val style = LocalSoulbeetTypography.current.titleLg
    val width = rememberTextMeasurer().measure(title, style, softWrap = false).size.width + 1f
    val size = with(LocalDensity.current) {
        (style.fontSize.toPx() * minOf(1f, constraints.maxWidth / width)).toSp()
    }
    Text(title, modifier, style = style.copy(fontSize = size), color = LocalSoulbeetColors.current.textPrimary)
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
    onCloseMatchPicker: (item: String) -> Unit,
    onEditMatchDraft: (item: String, change: (MatchDraft) -> MatchDraft) -> Unit,
    onResolveImportChoice: (item: String, choice: FfiImportChoice) -> Unit,
    onCheckLibrary: (items: List<String>) -> Unit,
    importActions: LibraryImportActions,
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

    // They stay, as they were last known, until they are closed.
    var detailedId by rememberSaveable { mutableStateOf<String?>(null) }
    var lastDetailed by remember { mutableStateOf<Detailed?>(null) }
    val detailed = detailedId?.let { id -> groups.detailsOf(id) ?: lastDetailed?.takeIf { it.id == id } }
    SideEffect { lastDetailed = detailed }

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

    // The last import can go with the button that was pressed.
    val title = remember { FocusRequester() }
    var importsHaveFocus by remember { mutableStateOf(false) }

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
                        SheetTitle(
                            stringResource(R.string.android_transfers_title),
                            Modifier.focusRequester(title).focusable(),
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

                val imports = state.libraryImports
                val importsHadFocus = remember(imports.isThere) { importsHaveFocus }
                LaunchedEffect(imports.isThere) { if (importsHadFocus && !imports.isThere) title.requestFocusIfPresent() }
                CompositionLocalProvider(LocalPressGround provides ground) {
                    LibraryImports(
                        state = imports,
                        actions = importActions,
                        modifier = Modifier.padding(bottom = 14.dp).onFocusChanged { importsHaveFocus = it.hasFocus },
                    )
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

                    groups.isEmpty() -> if (imports.isLoading) {
                        LoadingImports()
                    } else if (!imports.isThere) {
                        EmptyTransfersCard(
                            title = stringResource(R.string.android_transfers_empty_title),
                            subtitle = stringResource(R.string.android_transfers_empty_sub),
                        )
                    }

                    else -> CompositionLocalProvider(LocalPressGround provides ground) {
                        TransferList(
                            groups = groups,
                            state = TransferListState(
                                matchPickers = state.matchPickers,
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
                                editMatches = onEditMatchDraft,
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

    detailed?.let { TransferDetailsDialog(it.title, it.details, onClose = { detailedId = null }) }

    state.discardReview?.let { review ->
        DiscardReviewDialog(
            review = review,
            onCheckAgain = onCheckDiscardAgain,
            onConfirm = onConfirmDiscard,
            onClose = onCloseDiscardReview,
        )
    }
}

private data class Detailed(val id: String, val title: String, val details: FfiTransferDetails)

/** Of a group, or of a song in one by its item. */
private fun List<FfiTransferGroup>.detailsOf(id: String): Detailed? =
    find { it.groupId == id }?.let { Detailed(id, it.title, it.details) }
        ?: asSequence().flatMap { it.items }.find { it.item == id }
            ?.let { song -> song.details?.let { Detailed(id, song.title, it) } }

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
