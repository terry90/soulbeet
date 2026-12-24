package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.Icons
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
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
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.LibraryImportActions
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.data.allowsChanges
import org.soulbeet.app.data.hasList
import org.soulbeet.app.data.listFreshness
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.OfflineMessage
import org.soulbeet.app.ui.components.SheetContent
import org.soulbeet.app.UiNotice
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiTransferDetails
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiWaiting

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
    onDiagnose: suspend (jobId: String) -> Result<FfiDiagnosis>,
    /** For what waits for a source. */
    onPickSource: (FfiWaiting) -> Unit = {},
    onAskAgain: (FfiWaiting) -> Unit = {},
    onDismissWaiting: (FfiWaiting) -> Unit = {},
    /** Asks for the list again, until the answer is there or it failed. */
    onReconnect: suspend () -> Unit = {},
    onGoOnline: () -> Unit = {},
    notice: UiNotice? = state.notice,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val snapshot = state.transferSnapshot
    val freshness = state.listFreshness
    val retry = rememberListRetry(onReconnect)
    val groups = snapshot?.groups.orEmpty()
    val open = groups.filter { it.section != FfiTransferSection.COMPLETED }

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

    // The last import can go with the button that was pressed.
    val title = remember { TitleFocus() }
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
            val scroll = rememberScrollState()
            val hasRows = freshness.hasList && groups.isNotEmpty()
            ReadOut(if (hasRows) groups else emptyList(), state.matchPickers)
            // It stays while the list scrolls under it.
            Box(Modifier.fillMaxWidth()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TitleWithStatus(
                        title = stringResource(R.string.android_transfers_title),
                        freshness = freshness,
                        retry = retry,
                        // To 8 dp before the target of the cross.
                        reach = 9.dp,
                        modifier = Modifier.weight(1f),
                        focus = title,
                    )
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
                if (scroll.canScrollBackward) {
                    HorizontalDivider(color = colors.borderSubtle, modifier = Modifier.align(Alignment.BottomCenter))
                }
            }
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f, fill = false)
                    .verticalScroll(scroll)
                    .onGloballyPositioned { ground.content = it }
                    .settles(hasRows)
                    .padding(start = 20.dp, top = 14.dp, end = 20.dp, bottom = 32.dp),
            ) {
                CompositionLocalProvider(LocalPressGround provides ground) {
                    val imports = state.libraryImports
                    val importsHadFocus = remember(imports.isThere) { importsHaveFocus }
                    LaunchedEffect(imports.isThere) { if (importsHadFocus && !imports.isThere) title.take() }
                    LibraryImports(
                        state = imports,
                        actions = importActions,
                        modifier = Modifier.padding(bottom = 14.dp).onFocusChanged { importsHaveFocus = it.hasFocus },
                    )
                    val isOffline = state.offlineShown != OfflineShown.ONLINE
                    val offlineMessage = @Composable {
                        OfflineMessage(stringResource(R.string.android_transfers_offline_sub), state.offlineShown, onGoOnline)
                    }
                    val missing = when {
                        hasRows || isOffline -> null
                        freshness == FfiFreshness.OFF -> NoRows.SIGNED_OUT
                        freshness.hasList -> NoRows.NONE
                        else -> null
                    }
                    if (!hasRows) {
                        // Imports in sight say enough where only downloads are missing.
                        if (missing != NoRows.NONE || !imports.isThere) {
                            InPlaceOfRows(cards = NoRows.entries.map { @Composable { EmptyTransfersCard(it) } } + offlineMessage) {
                                when {
                                    isOffline -> offlineMessage()
                                    missing == null -> FirstList(isLate = freshness == FfiFreshness.UNANSWERED, retry)
                                    missing == NoRows.NONE && imports.isLoading -> LoadingImports()
                                    else -> EmptyTransfersCard(missing)
                                }
                            }
                        }
                    } else {
                        TransferList(
                            groups = groups,
                            state = TransferListState(
                                freshness = freshness,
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
                                pickSource = onPickSource,
                                askAgain = onAskAgain,
                                dismissWaiting = onDismissWaiting,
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

    detailed?.let {
        TransferDetailsDialog(it.title, it.details, it.lossyService, onDiagnose, onClose = { detailedId = null })
    }

    state.discardReview?.let { review ->
        DiscardReviewDialog(
            review = review,
            onCheckAgain = onCheckDiscardAgain,
            isHeld = !freshness.allowsChanges,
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

/** Why there is no row, once no first list is on its way. */
private enum class NoRows(@StringRes val title: Int, @StringRes val subtitle: Int?) {
    /** The server refused the session, and asking again would not change that. */
    SIGNED_OUT(R.string.errors_session_expired, null),
    NONE(R.string.downloads_none_active, R.string.android_transfers_empty_sub),
}

@Composable
private fun EmptyTransfersCard(why: NoRows) {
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
            verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
        ) {
            Text(stringResource(why.title), color = colors.textPrimary, textAlign = TextAlign.Center, style = type.body)
            why.subtitle?.let {
                Text(stringResource(it), color = colors.textSecondary, textAlign = TextAlign.Center, style = type.bodySm)
            }
        }
    }
}
