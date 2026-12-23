package org.soulbeet.app.ui.screens

import androidx.annotation.PluralsRes
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.automirrored.outlined.QueueMusic
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.MusicNote
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import java.util.Locale
import kotlin.math.roundToInt
import org.soulbeet.app.R
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchPickerUiState
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.TransferRequest
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiSongOffer
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferNote
import org.soulbeet.core.FfiTransferProblem
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferState

/** From this width on, the main button of a row fits beside its text. */
private val WideList = 560.dp

/** What the end of a row leaves to its text before it gives up its words. */
private val LeadWidth = 200.dp
private val SongWidth = 128.dp

/** What is open, and what the server was asked, beside the downloads themselves. */
internal class TransferListState(
    /** By the item of the kept import. */
    val matchPickers: Map<String, MatchPickerUiState> = emptyMap(),
    /** The connection is gone, so nothing is sent. */
    val heldBack: Boolean = false,
    /** The items the server was asked to stop. */
    val stopping: Set<String> = emptySet(),
    /** By item. */
    val refusals: Map<String, TransferRefusal> = emptyMap(),
    /** The groups whose songs are shown. */
    val openAlbums: Set<String> = emptySet(),
)

/** What the list asks for. */
internal class TransferListActions(
    val stop: (items: List<FfiTransferItem>) -> Unit,
    val clearHistory: () -> Unit,
    val remove: (items: List<String>) -> Unit,
    val reviewDiscard: (item: String, title: String) -> Unit,
    val findMatches: (item: String) -> Unit,
    val closeMatches: (item: String) -> Unit,
    val editMatches: (item: String, change: (MatchDraft) -> MatchDraft) -> Unit,
    val import: (item: String, choice: FfiImportChoice) -> Unit,
    /** By the id of a group, or by the item of a song in it. */
    val showDetails: (id: String) -> Unit,
    val showSongs: (groupId: String, show: Boolean) -> Unit,
)

private fun TransferListActions.start(action: FfiTransferAction, group: FfiTransferGroup) {
    val kept = group.keptItem
    when (action) {
        FfiTransferAction.TRY_AGAIN, FfiTransferAction.MATCH_AGAIN -> kept?.let { import(it, FfiImportChoice.Auto) }
        FfiTransferAction.CHOOSE_MATCH -> kept?.let(findMatches)
        FfiTransferAction.CURRENT_TAGS -> kept?.let { import(it, FfiImportChoice.AsIs) }
        FfiTransferAction.STOP_DOWNLOADS -> stop(group.items.filter { it.canCancel })
        FfiTransferAction.DETAILS -> showDetails(group.groupId)
        FfiTransferAction.REMOVE_FROM_LIST -> remove(group.removable)
        FfiTransferAction.DISCARD -> kept?.let { reviewDiscard(it, group.title) }
        // Picked in Search.
        FfiTransferAction.PICK_SOURCE -> {}
    }
}

/** What is asked of one song of an album. */
private fun TransferListActions.startSong(action: FfiTransferAction, item: String) = when (action) {
    FfiTransferAction.TRY_AGAIN -> import(item, FfiImportChoice.Auto)
    FfiTransferAction.DETAILS -> showDetails(item)
    FfiTransferAction.REMOVE_FROM_LIST -> remove(listOf(item))
    // Asked for by the card.
    else -> {}
}

/** What needs its listener, then what is moving, then what is over. The groups come in this order. */
@Composable
internal fun TransferList(
    groups: List<FfiTransferGroup>,
    state: TransferListState,
    /** The card to hand the focus to, by its place in [groups]. */
    focusNext: Int,
    onFocused: () -> Unit,
    actions: TransferListActions,
    modifier: Modifier = Modifier,
) {
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val listWidth = maxWidth
        val isWide = listWidth >= WideList
        Column(verticalArrangement = Arrangement.spacedBy(if (isWide) 32.dp else 28.dp)) {
            FfiTransferSection.entries.forEach { section ->
                val rows = groups.withIndex().filter { it.value.section == section }
                if (rows.isEmpty()) return@forEach
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    SectionHeading(section, actions.clearHistory)
                    // Rows with a button stand by themselves, the others share a card. A shared card is
                    // told apart by its place among them, so it stays when its first row goes.
                    var sharedCards = 0
                    shareCards(rows) { it.value.main == null }.forEach { card ->
                        val first = card.first().value
                        key(if (first.main == null) sharedCards++ else first.groupId) {
                            Surface(
                                color = LocalSoulbeetColors.current.surface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, LocalSoulbeetColors.current.borderSubtle),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column {
                                    card.forEachIndexed { nth, (place, group) ->
                                        if (nth > 0) HorizontalDivider(color = LocalSoulbeetColors.current.borderSubtle)
                                        key(group.groupId) {
                                            val focus = remember { FocusRequester() }
                                            LaunchedEffect(focusNext == place) {
                                                if (focusNext == place) {
                                                    focus.requestFocusIfPresent()
                                                    onFocused()
                                                }
                                            }
                                            TransferRow(
                                                group = group,
                                                state = state,
                                                listWidth = listWidth,
                                                actions = actions,
                                                modifier = Modifier
                                                    .focusRequester(focus)
                                                    .focusGroup(),
                                            )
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

private fun <T> shareCards(rows: List<T>, shares: (T) -> Boolean): List<List<T>> =
    rows.fold(mutableListOf<MutableList<T>>()) { cards, row ->
        val last = cards.lastOrNull()
        if (last != null && shares(last.last()) && shares(row)) last += row else cards += mutableListOf(row)
        cards
    }

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SectionHeading(section: FfiTransferSection, onClearHistory: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val (title, hint) = when (section) {
        FfiTransferSection.NEEDS_SOURCE -> R.string.downloads_needs_source to R.string.downloads_needs_source_hint
        FfiTransferSection.NEEDS_MATCH -> R.string.downloads_state_needs_match to R.string.downloads_needs_match_hint
        FfiTransferSection.FAILED -> R.string.downloads_state_failed to null
        FfiTransferSection.IN_PROGRESS -> R.string.downloads_state_in_progress to null
        FfiTransferSection.COMPLETED -> R.string.downloads_state_completed to R.string.downloads_clear_history_hint
    }
    Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
        // What does not fit beside the heading goes under it.
        FlowRow(horizontalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxWidth()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.align(Alignment.CenterVertically),
            ) {
                // With how far inside its icon the drawing starts, which is where the cards do.
                val icon: Triple<ImageVector, Color, Dp>? = when (section) {
                    FfiTransferSection.NEEDS_SOURCE, FfiTransferSection.NEEDS_MATCH -> Triple(Icons.Outlined.WarningAmber, colors.gold, 0.75.dp)
                    FfiTransferSection.FAILED -> Triple(Icons.Outlined.ErrorOutline, colors.crimsonText, 1.5.dp)
                    else -> null
                }
                icon?.let { (image, tint, inset) ->
                    Icon(
                        imageVector = image,
                        contentDescription = null,
                        tint = tint,
                        modifier = Modifier
                            .offset(x = -inset)
                            .size(18.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                }
                Text(
                    text = stringResource(title),
                    style = type.titleMd,
                    color = colors.textPrimary,
                    modifier = Modifier.semantics { heading() },
                )
            }
            if (section == FfiTransferSection.COMPLETED) {
                val line = with(LocalDensity.current) { type.bodySm.lineHeight.toDp() }
                TextButton(
                    onClick = onClearHistory,
                    shape = SoulbeetShapes.sm,
                    contentPadding = PaddingValues(horizontal = 8.dp),
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .reachesOver(start = 8.dp, end = 8.dp, vertical = ((48.dp - line) / 2).coerceAtLeast(0.dp))
                        .heightIn(min = 48.dp),
                ) {
                    Text(
                        text = stringResource(R.string.downloads_clear_history),
                        style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                        color = colors.textSecondary,
                    )
                }
            }
        }
        hint?.let { Text(text = stringResource(it), style = type.bodySm, color = colors.textSecondary) }
    }
}

/** Reaches over what is around it, so a large target takes no more room than what is seen of it. */
private fun Modifier.reachesOver(start: Dp, end: Dp, vertical: Dp) = layout { measurable, constraints ->
    val (left, y) = start.roundToPx() to vertical.roundToPx()
    val sides = left + end.roundToPx()
    val placeable = measurable.measure(constraints.offset(sides, 2 * y))
    layout(placeable.width - sides, placeable.height - 2 * y) { placeable.placeRelative(-left, -y) }
}

private data class ActionFace(@StringRes val label: Int, val icon: ImageVector, @StringRes val hint: Int? = null)

private fun face(action: FfiTransferAction): ActionFace = when (action) {
    FfiTransferAction.PICK_SOURCE -> ActionFace(R.string.downloads_pick_source, Icons.Outlined.Tune)
    FfiTransferAction.TRY_AGAIN -> ActionFace(R.string.downloads_try_again, Icons.Outlined.Refresh)
    FfiTransferAction.MATCH_AGAIN ->
        ActionFace(R.string.downloads_match_again, Icons.Outlined.Refresh, R.string.downloads_match_again_hint)
    FfiTransferAction.CHOOSE_MATCH ->
        ActionFace(R.string.downloads_choose_match, Icons.AutoMirrored.Outlined.QueueMusic)
    FfiTransferAction.CURRENT_TAGS -> ActionFace(
        R.string.downloads_current_tags,
        Icons.AutoMirrored.Outlined.DriveFileMove,
        R.string.downloads_current_tags_hint,
    )
    FfiTransferAction.STOP_DOWNLOADS -> ActionFace(R.string.downloads_cancel_album, Icons.Outlined.Close)
    FfiTransferAction.DETAILS -> ActionFace(R.string.downloads_diag_details, Icons.Outlined.Info)
    FfiTransferAction.REMOVE_FROM_LIST -> ActionFace(R.string.downloads_dismiss, Icons.Outlined.Close)
    FfiTransferAction.DISCARD ->
        ActionFace(R.string.downloads_discard_files, Icons.Outlined.DeleteOutline, R.string.downloads_discard_files_hint)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TransferRow(
    group: FfiTransferGroup,
    state: TransferListState,
    listWidth: Dp,
    actions: TransferListActions,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val line = type.bodySm.inLinesOf(19.5.sp)
    val kept = group.keptItem
    val matchPicker = kept?.let { state.matchPickers[it] }
    val isFinding = matchPicker?.isFinding == true
    val openDraft = matchPicker?.draft?.takeIf { matchPicker.isOpen }
    val songsOpen = group.isAlbum && group.groupId in state.openAlbums
    val isWide = listWidth >= WideList
    // What is seen ends as far from the right edge of the card as it starts from the left one.
    val margin = if (isWide) 16.dp else 14.dp
    val rowWidth = listWidth - margin * 2
    // The word goes under the artist where it would take the room of the title.
    val isOver = group.section == FfiTransferSection.COMPLETED && group.items.all { it.state == FfiTransferState.CANCELLED }
    val overLabel = stringResource(R.string.downloads_state_cancelled)
    val isOverBeside = isOver && fitsInto(rowWidth - LeadWidth - 12.dp, overLabel)
    // After the words, so that a mark on a line of its own starts at the edge.
    val markGap = if (group.lossyService != null) 4.dp else 0.dp
    // While its matches load or show, the button is about them.
    val main = group.main?.let {
        if (isFinding || openDraft != null) FfiTransferAction.CHOOSE_MATCH else it
    }
    val stoppable = group.items.filter { it.canCancel }
    val isStopping = stoppable.isNotEmpty() && stoppable.all { it.item in state.stopping }
    val notStopped = TransferRefusal.of(group, state.refusals, setOf(TransferRequest.STOP))
    // While the picker is open, an answer to what was asked in it stands in it.
    val notImported =
        TransferRefusal.of(group, state.refusals, setOf(TransferRequest.FIND_MATCHES, TransferRequest.IMPORT))
    val isInside = openDraft?.asked != null
    val button: (@Composable (Modifier) -> Unit)? = group.main?.let { action ->
        { width ->
            MainButton(
                action = action,
                title = group.title,
                isKept = group.keptItem != null,
                isFinding = isFinding,
                isOpen = openDraft != null,
                isImporting = group.importSent,
                onClick = {
                    if (kept != null && openDraft != null) actions.closeMatches(kept) else actions.start(action, group)
                },
                modifier = width,
            )
        }
    }

    Column(modifier.fillMaxWidth()) {
        // The picker starts with air of its own.
        val below = if (openDraft != null) 0.dp else 14.dp
        Column(Modifier.padding(start = margin, top = 14.dp, end = margin, bottom = below)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier
                        .weight(1f)
                        .then(
                            when {
                                group.isAlbum -> Modifier.opensSongs(songsOpen) {
                                    actions.showSongs(group.groupId, it)
                                }
                                group.opensDetails -> Modifier
                                    .clip(SoulbeetShapes.sm)
                                    .clickable(role = Role.Button) { actions.showDetails(group.groupId) }
                                else -> Modifier
                            },
                        ),
                ) {
                    Box(
                        contentAlignment = Alignment.Center,
                        modifier = Modifier
                            .size(44.dp)
                            .background(colors.surfaceHigh, SoulbeetShapes.sm),
                    ) {
                        Icon(
                            imageVector = if (group.isAlbum) Icons.Outlined.Album else Icons.Outlined.MusicNote,
                            contentDescription = null,
                            tint = colors.textSecondary,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                    Column(Modifier.weight(1f)) {
                        Text(
                            text = group.title,
                            style = type.body.copy(fontWeight = FontWeight.SemiBold).inLinesOf(20.25.sp),
                            color = colors.textPrimary,
                        )
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            if (group.artist.isNotBlank()) {
                                val artist = if (group.isAlbum) "${group.artist} ·" else group.artist
                                val gap = if (group.isAlbum) 0.dp else markGap
                                Text(artist, Modifier.padding(end = gap), style = line, color = colors.textSecondary)
                            }
                            if (group.isAlbum) {
                                Row(Modifier.padding(end = markGap), verticalAlignment = Alignment.CenterVertically) {
                                    Text(
                                        text = pluralStringResource(
                                            R.plurals.android_plural_tracks,
                                            group.items.size,
                                            group.items.size,
                                        ),
                                        style = line,
                                        color = colors.textSecondary,
                                    )
                                    Spacer(Modifier.width(4.dp))
                                    Icon(
                                        imageVector = if (songsOpen) {
                                            Icons.Filled.KeyboardArrowUp
                                        } else {
                                            Icons.Filled.KeyboardArrowDown
                                        },
                                        contentDescription = null,
                                        tint = colors.textSecondary,
                                        modifier = Modifier.size(16.dp),
                                    )
                                }
                            }
                            group.lossyService?.let {
                                LossyMark(it, Modifier.align(Alignment.CenterVertically))
                            }
                        }
                        if (isOver && !isOverBeside) Text(overLabel, style = line, color = colors.textSecondary)
                        // A part that does not fit goes to the next line as a whole.
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            val parts = group.notes.map { noteText(it) }
                            parts.forEachIndexed { nth, part ->
                                Text(
                                    text = if (nth < parts.lastIndex) "$part ·" else part,
                                    style = line,
                                    color = colors.textPrimary,
                                )
                            }
                        }
                    }
                }
                if (isWide) button?.invoke(Modifier.widthIn(min = 200.dp))
                if (isOverBeside) {
                    Text(overLabel, style = type.bodySm, color = colors.textSecondary)
                } else if (!isOver) {
                    RowEnd(group, rowWidth, isStopping) { actions.stop(stoppable) }
                }
                RowMenu(
                    title = group.title,
                    menu = group.menu.filter { it != main },
                    isStopping = isStopping,
                    isImporting = group.importSent,
                    margin = margin,
                ) { actions.start(it, group) }
            }
            if (!isWide && button != null) {
                Spacer(Modifier.size(14.dp))
                button(Modifier.fillMaxWidth())
            }
            listOfNotNull(notStopped, notImported.takeUnless { isInside }).forEach {
                // In a wide row it starts where the text does.
                TransferReason(it.reason, Modifier.padding(start = if (isWide) 56.dp else 0.dp, top = 10.dp))
            }
        }
        if (kept != null && openDraft != null) {
            MatchPicker(
                draft = openDraft,
                locks = PickerLocks(busy = group.importSent, heldBack = state.heldBack),
                isWide = isWide,
                reload = matchPicker?.reloadRefusal?.let { MatchReload(it, isLoading = isFinding) },
                refusal = notImported?.reason?.takeIf { isInside },
                actions = MatchPickerActions(
                    edit = { actions.editMatches(kept, it) },
                    import = { actions.import(kept, it) },
                    loadAgain = { actions.findMatches(kept) },
                ),
                modifier = Modifier.padding(horizontal = margin),
            )
        }
        if (songsOpen) {
            HorizontalDivider(color = colors.borderSubtle)
            Column(Modifier.padding(horizontal = margin, vertical = 4.dp)) {
                group.items.forEach { item ->
                    SongRow(
                        item = item,
                        offer = group.songOffers.find { it.item == item.item },
                        width = rowWidth,
                        margin = margin,
                        isStopping = item.item in state.stopping,
                        isImporting = group.importSent,
                        onStop = { actions.stop(listOf(item)) },
                        onPick = { actions.startSong(it, item.item) },
                    )
                }
            }
        }
    }
}

/** The first and the last line are as high as those between them. */
internal fun TextStyle.inLinesOf(height: TextUnit) = copy(
    lineHeight = height,
    lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
)

@Composable
private fun LossyMark(service: String, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    Text(
        text = stringResource(R.string.modal_lossy_chip, service.uppercase(Locale.ROOT)),
        style = LocalSoulbeetTypography.current.monoXs,
        color = colors.gold,
        modifier = modifier
            .background(colors.goldSurface, SoulbeetShapes.sm)
            .border(1.dp, colors.gold.copy(alpha = 0.35f), SoulbeetShapes.sm)
            .padding(horizontal = 6.dp, vertical = 2.dp),
    )
}

/** Why the server refused what was asked. */
@Composable
internal fun TransferReason(reason: String, modifier: Modifier = Modifier) {
    Text(
        text = reason,
        style = LocalSoulbeetTypography.current.bodySm,
        color = LocalSoulbeetColors.current.crimsonText,
        modifier = modifier.semantics { liveRegion = LiveRegionMode.Polite },
    )
}

/** What the card is asked to do right now. */
@StringRes
private fun doing(group: FfiTransferGroup, picker: MatchPickerUiState?): Int? = when {
    group.keptItem == null -> null
    group.importSent -> R.string.downloads_importing
    picker?.isFinding == true -> R.string.downloads_finding_matches
    else -> null
}

/**
 * Has what a card begins to do read out, as its button only changes its words, and how many matches
 * were found, as the focus stays on the button. It stands outside of what scrolls, since a card that
 * is out of sight is not read. What is under way on a card that comes was said before.
 */
@Composable
internal fun ReadOut(groups: List<FfiTransferGroup>, pickers: Map<String, MatchPickerUiState>) {
    val before = remember { mutableMapOf<String, Int?>() }
    val said = remember { arrayOf<Pair<String, String>?>(null) }
    val now = groups.associate { it.groupId to doing(it, pickers[it.keptItem]) }
    for (group in groups) {
        val id = group.groupId
        if (id !in before || before[id] == now[id]) continue
        val doing = now[id]
        val picker = pickers[group.keptItem]
        val found = picker?.draft?.takeIf { picker.isOpen && picker.reloadRefusal == null }?.found?.candidates?.size
        val words = when {
            doing != null -> stringResource(doing)
            before[id] != R.string.downloads_finding_matches || found == null -> null
            found == 0 -> stringResource(R.string.downloads_picker_no_matches)
            else -> pluralStringResource(R.plurals.android_plural_matches_found, found, found)
        }
        val isAlone = now.none { (other, doing) -> other != id && doing != null }
        if (words != null) {
            said[0] = id to if (isAlone) words else "${group.title}, $words"
        } else if (said[0]?.first == id) {
            said[0] = null
        }
    }
    // Once the matches are hidden, nobody needs to hear how many there were.
    val last = said[0]?.first
    val isOpen = pickers[groups.find { it.groupId == last }?.keptItem]?.isOpen == true
    if (!isOpen && now[last] == null) said[0] = null
    before.clear()
    before += now
    val words = said[0]?.second
    // What takes no room at all is not read.
    Box(Modifier.size(0.dp)) {
        Box(
            Modifier
                .requiredSize(1.dp)
                .semantics {
                    liveRegion = LiveRegionMode.Polite
                    if (words != null) contentDescription = words
                },
        )
    }
}

private fun Modifier.opensSongs(open: Boolean, onChange: (Boolean) -> Unit) = this
    .clip(SoulbeetShapes.sm)
    .clickable(role = Role.Button) { onChange(!open) }
    .semantics {
        if (open) {
            collapse { onChange(false); true }
        } else {
            expand { onChange(true); true }
        }
    }

@Composable
private fun MainButton(
    action: FfiTransferAction,
    title: String,
    isKept: Boolean,
    isFinding: Boolean,
    isOpen: Boolean,
    isImporting: Boolean,
    onClick: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    // What is open can be hidden also while it is imported or loads again.
    val isBusy = !isOpen && (isFinding || isImporting)
    val word = stringResource(face(action).label)
    val finding = stringResource(R.string.downloads_finding_matches)
    val importing = stringResource(R.string.downloads_importing)
    val hide = stringResource(R.string.downloads_hide_matches)
    val label = when {
        isOpen -> hide
        isImporting -> importing
        isFinding -> finding
        else -> word
    }
    val style = type.body.copy(fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
    val asks = action == FfiTransferAction.CHOOSE_MATCH || action == FfiTransferAction.PICK_SOURCE
    val isGold = asks && !isOpen
    // Hide matches and Try again stand in one place. A press right after the words changed was
    // meant for the ones before.
    val place = remember { PressPlace() }
    val said = remember { arrayOf(label) }
    SideEffect {
        if (said[0] != label) {
            said[0] = label
            place.press()
        }
    }
    Button(
        // It keeps its colours, and the focus, while it waits.
        onClick = { if (place.press() && !isBusy) onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = if (isGold) colors.gold else colors.surfaceHigh,
            contentColor = if (isGold) colors.sunken else colors.textPrimary,
        ),
        border = if (isGold) null else BorderStroke(1.dp, colors.borderDefault),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 8.dp),
        // Every row has one, so it says which it is.
        modifier = modifier
            .heldAfterMoves(rememberHold(does = action))
            .heightIn(min = 48.dp)
            .semantics {
                contentDescription = "$label: $title"
                if (isBusy) disabled()
            },
    ) {
        // Everything it can say lies in one place, so its size never changes.
        Box(contentAlignment = Alignment.Center) {
            fun now(said: String) = if (said == label) said else ""
            ChangingWords(listOf(word), now(word), style = style)
            if (isKept) {
                for (wait in listOf(finding, importing)) {
                    ChangingWords(emptyList(), now(wait), working = wait, style = style)
                }
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = if (label == hide) Modifier else Modifier.alpha(0f).clearAndSetSemantics {},
                ) {
                    Text(hide, style = style)
                    Icon(Icons.Filled.KeyboardArrowUp, contentDescription = null, modifier = Modifier.size(18.dp))
                }
            }
        }
    }
}

@Composable
private fun RowEnd(group: FfiTransferGroup, rowWidth: Dp, isStopping: Boolean, onStop: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    when (group.section) {
        FfiTransferSection.NEEDS_SOURCE, FfiTransferSection.NEEDS_MATCH, FfiTransferSection.FAILED -> {}
        FfiTransferSection.IN_PROGRESS -> {
            if (group.items.none { it.canCancel }) {
                // As large as the ring before it, which it follows.
                CircularProgressIndicator(
                    color = colors.accentText,
                    trackColor = colors.surfaceHighest,
                    strokeWidth = RingStroke,
                    modifier = Modifier.size(RingSize),
                )
            } else {
                StopButton(
                    percent = group.percent.toInt(),
                    action = if (group.isAlbum) R.string.downloads_cancel_album else R.string.downloads_cancel_download,
                    title = group.title,
                    isStopping = isStopping,
                    onClick = onStop,
                )
            }
        }
        FfiTransferSection.COMPLETED -> InLibrary(room = rowWidth - LeadWidth - 12.dp)
    }
}

/** Whether [label] with [beside] it fits into [room] on one line. */
@Composable
private fun fitsInto(room: Dp, label: String, beside: Dp = 0.dp): Boolean {
    val style = LocalSoulbeetTypography.current.bodySm
    val words = rememberTextMeasurer().measure(label, style, softWrap = false).size.width
    return with(LocalDensity.current) { words.toDp() } + beside <= room
}

/** Only the check stays where the words do not fit into [room]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun InLibrary(room: Dp) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    val label = stringResource(R.string.downloads_state_in_library)
    if (fitsInto(room, label, beside = 22.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(
                imageVector = Icons.Outlined.Check,
                contentDescription = null,
                tint = colors.leafText,
                modifier = Modifier.size(16.dp),
            )
            Spacer(Modifier.width(6.dp))
            Text(text = label, style = style, color = colors.leafText, softWrap = false)
        }
    } else {
        TooltipBox(
            positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
            tooltip = { PlainTooltip { Text(label) } },
            state = rememberTooltipState(),
        ) {
            Icon(
                imageVector = Icons.Outlined.Check,
                contentDescription = label,
                tint = colors.leafText,
                // The check ends 2 dp inside its icon.
                modifier = Modifier
                    .offset(x = 2.dp)
                    .size(16.dp),
            )
        }
    }
}

/** A target is 48 dp high and the tile beside it 44. It must not make the row higher. */
private val TargetReach = 2.dp

/** The row of a song is 52 dp high with and without a target, of which its air takes 12. */
private val SongTargetReach = 4.dp

private val RingSize = 36.dp
private val RingStroke = 2.5.dp

/** How much is downloaded, around the cross that stops it. The target reaches over the ring. */
@Composable
private fun StopButton(
    percent: Int,
    @StringRes action: Int,
    title: String,
    /** The server was asked to already. */
    isStopping: Boolean,
    reach: Dp = TargetReach,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    IconButton(
        // It keeps its colours, and the focus, while it waits.
        onClick = { if (!isStopping) onClick() },
        modifier = Modifier
            .reachesOver(start = 6.dp, end = 6.dp, vertical = reach)
            .size(48.dp)
            .semantics { if (isStopping) disabled() },
    ) {
        Canvas(Modifier.size(RingSize)) {
            val stroke = Stroke(width = RingStroke.toPx(), cap = StrokeCap.Round)
            val edge = stroke.width / 2
            val ring = Size(size.width - stroke.width, size.height - stroke.width)
            drawArc(colors.surfaceHighest, 0f, 360f, false, Offset(edge, edge), ring, style = stroke)
            if (percent > 0) {
                drawArc(colors.leafSolid, -90f, 3.6f * percent, false, Offset(edge, edge), ring, style = stroke)
            }
        }
        Icon(
            imageVector = Icons.Outlined.Close,
            contentDescription = "${stringResource(action)}: $title",
            tint = colors.textSecondary,
            modifier = Modifier.size(14.dp),
        )
    }
}

/** One state for each song, in the order of the album. */
@Composable
private fun SongRow(
    item: FfiTransferItem,
    /** Why it failed, and what is behind its dots. */
    offer: FfiSongOffer?,
    width: Dp,
    margin: Dp,
    isStopping: Boolean,
    isImporting: Boolean,
    onStop: () -> Unit,
    onPick: (FfiTransferAction) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .padding(vertical = 6.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(
                text = item.title,
                style = type.body.copy(fontWeight = FontWeight.Normal, fontSize = 14.sp).inLinesOf(20.sp),
                color = colors.textPrimary,
            )
            offer?.let {
                Text(
                    text = stringResource(problemText(it.problem)),
                    style = type.bodySm.inLinesOf(19.5.sp),
                    color = colors.textSecondary,
                )
            }
        }
        when (item.state) {
            FfiTransferState.IN_LIBRARY -> InLibrary(room = width - SongWidth - 12.dp)
            FfiTransferState.FAILED -> Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.widthIn(max = width / 2),
            ) {
                Icon(
                    imageVector = Icons.Outlined.ErrorOutline,
                    contentDescription = null,
                    tint = colors.crimsonText,
                    modifier = Modifier.size(16.dp),
                )
                Text(text = songStatus(item), style = type.bodySm, color = colors.crimsonText)
            }
            else -> Text(
                text = songStatus(item),
                style = type.bodySm.copy(textAlign = TextAlign.End),
                color = colors.textSecondary,
                modifier = Modifier.widthIn(max = width / 2),
            )
        }
        if (item.canCancel) {
            StopButton(
                percent = item.percent(),
                action = R.string.downloads_cancel_download,
                title = item.title,
                isStopping = isStopping,
                reach = SongTargetReach,
                onClick = onStop,
            )
        }
        RowMenu(
            title = item.title,
            menu = offer?.menu.orEmpty(),
            isStopping = false,
            isImporting = isImporting,
            margin = margin,
            // The dots are narrow, and nothing before them is pressed.
            before = 22.dp,
            reach = SongTargetReach,
            onPick = onPick,
        )
    }
}

private fun FfiTransferItem.percent(): Int = progress.roundToInt().coerceIn(0, 100)

@Composable
private fun songStatus(item: FfiTransferItem): String = when (item.state) {
    FfiTransferState.QUEUED -> stringResource(R.string.downloads_state_queued)
    FfiTransferState.DOWNLOADING ->
        stringResource(R.string.downloads_percent, item.percent().toString())
    FfiTransferState.ORGANIZING -> stringResource(
        if (item.isWaiting) R.string.downloads_state_waiting else R.string.downloads_adding_to_library,
    )
    FfiTransferState.IN_LIBRARY -> stringResource(R.string.downloads_state_in_library)
    FfiTransferState.NEEDS_MATCH -> stringResource(R.string.downloads_state_needs_match)
    FfiTransferState.FAILED -> stringResource(R.string.downloads_state_failed)
    FfiTransferState.CANCELLED -> stringResource(R.string.downloads_state_cancelled)
}

@Composable
private fun noteText(note: FfiTransferNote): String = when (note) {
    is FfiTransferNote.Problem -> stringResource(problemText(note.problem))
    is FfiTransferNote.NeedAttention -> countOf(R.plurals.downloads_need_attention, note.songs)
    is FfiTransferNote.AlreadyIn -> stringResource(R.string.downloads_already_in, note.songs.toInt())
    is FfiTransferNote.ImportedSongs -> stringResource(R.string.activity_count_imported, note.songs.toInt())
    is FfiTransferNote.StillDownloading -> stringResource(R.string.downloads_still_downloading, note.songs.toInt())
    is FfiTransferNote.AddingSongs -> countOf(R.plurals.downloads_adding_count, note.songs)
    is FfiTransferNote.Cancelled -> stringResource(R.string.downloads_batch_cancelled, note.songs.toInt())
    is FfiTransferNote.FailedSongs -> stringResource(R.string.downloads_batch_failed, note.songs.toInt())
    is FfiTransferNote.Downloading -> stringResource(R.string.downloads_downloading_pct, note.percent.toString())
    is FfiTransferNote.Queued -> {
        val position = note.position?.toString()
        when {
            position == null && note.atSource -> stringResource(R.string.downloads_queued_at_source)
            position == null -> stringResource(R.string.downloads_state_queued)
            note.atSource -> stringResource(R.string.downloads_queued_pos_source, position)
            else -> stringResource(R.string.downloads_queued_pos, position)
        }
    }
    is FfiTransferNote.Waiting -> stringResource(R.string.downloads_state_waiting_ahead, note.ahead.toString())
    FfiTransferNote.Adding -> stringResource(R.string.downloads_adding_to_library)
}

@Composable
private fun countOf(@PluralsRes words: Int, songs: UInt): String =
    pluralStringResource(words, songs.toInt(), songs.toInt())

@StringRes
internal fun problemText(problem: FfiTransferProblem): Int = when (problem) {
    FfiTransferProblem.SOURCE_OFFLINE -> R.string.downloads_problem_source_offline
    FfiTransferProblem.SOURCE_REFUSED -> R.string.downloads_problem_source_refused
    FfiTransferProblem.TOOK_TOO_LONG -> R.string.downloads_problem_too_long
    FfiTransferProblem.BAD_FILE -> R.string.downloads_problem_bad_file
    FfiTransferProblem.DISK_FULL -> R.string.downloads_problem_disk_full
    FfiTransferProblem.DOWNLOAD_FAILED -> R.string.downloads_problem_download_failed
    FfiTransferProblem.NOT_ADDED -> R.string.downloads_problem_not_added
    FfiTransferProblem.NOT_LISTED -> R.string.downloads_problem_not_listed
    FfiTransferProblem.ADDED_WITH_PROBLEM -> R.string.downloads_problem_added_with_problem
    FfiTransferProblem.ALREADY_OWNED -> R.string.downloads_problem_already_owned
    FfiTransferProblem.NOT_FOUND -> R.string.downloads_problem_not_found
}

/** The dots, not their target, end where the text of other rows does. The target stays inside the card. */
@Composable
private fun RowMenu(
    title: String,
    menu: List<FfiTransferAction>,
    /** The server was asked to stop all it can already. */
    isStopping: Boolean,
    /** The kept download is being imported. */
    isImporting: Boolean,
    margin: Dp,
    /** How far the target goes over what stands before it, and over the row. */
    before: Dp = 12.dp,
    reach: Dp = TargetReach,
    onPick: (FfiTransferAction) -> Unit,
) {
    if (menu.isEmpty()) return
    val colors = LocalSoulbeetColors.current
    val touches = remember { MutableInteractionSource() }
    var expanded by remember { mutableStateOf(false) }
    Box(Modifier.reachesOver(start = before, end = margin, vertical = reach)) {
        Box(
            contentAlignment = Alignment.CenterEnd,
            modifier = Modifier
                .size(48.dp)
                .clickable(interactionSource = touches, indication = null, role = Role.Button) { expanded = true },
        ) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .padding(end = margin + DotsHalfWidth - DotsCircle / 2)
                    .size(DotsCircle)
                    .clip(SoulbeetShapes.full)
                    .background(if (expanded) colors.surfaceHighest else Color.Transparent)
                    .indication(touches, ripple()),
            ) {
                Icon(
                    imageVector = Icons.Filled.MoreVert,
                    contentDescription = stringResource(R.string.android_common_more_options_item_cd, title),
                    tint = if (expanded) colors.textPrimary else colors.textSecondary,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
        if (expanded) {
            val density = LocalDensity.current
            Popup(
                popupPositionProvider = remember(margin, density) {
                    with(density) { MenuPlace(end = margin.roundToPx(), gap = 4.dp.roundToPx()) }
                },
                onDismissRequest = { expanded = false },
                properties = PopupProperties(focusable = true),
            ) {
                Surface(
                    color = colors.surfaceHigh,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    shadowElevation = 8.dp,
                    modifier = Modifier.width(280.dp),
                ) {
                    Column(Modifier.verticalScroll(rememberScrollState()).padding(5.dp)) {
                        menu.forEach { action ->
                            if (action == FfiTransferAction.DISCARD && menu.size > 1) {
                                HorizontalDivider(
                                    color = colors.borderDefault,
                                    modifier = Modifier.padding(vertical = 6.dp),
                                )
                            }
                            val isAsked = when (action) {
                                FfiTransferAction.STOP_DOWNLOADS -> isStopping
                                FfiTransferAction.TRY_AGAIN,
                                FfiTransferAction.MATCH_AGAIN,
                                FfiTransferAction.CHOOSE_MATCH,
                                FfiTransferAction.CURRENT_TAGS,
                                -> isImporting
                                else -> false
                            }
                            RowMenuItem(action, enabled = !isAsked) {
                                expanded = false
                                onPick(action)
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Ends where the content of its card does, under the dots or, without room there, above them. */
private class MenuPlace(private val end: Int, private val gap: Int) : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ): IntOffset {
        val lowest = windowSize.height - popupContentSize.height
        val under = anchorBounds.bottom + gap
        val above = anchorBounds.top - gap - popupContentSize.height
        return IntOffset(
            x = (anchorBounds.right - end - popupContentSize.width).coerceAtLeast(0),
            y = if (under > lowest && above >= 0) above else under.coerceIn(0, lowest.coerceAtLeast(0)),
        )
    }
}

private val DotsCircle = 24.dp

/** Of the dots drawn in the middle of their 20 dp icon. */
private val DotsHalfWidth = 1.67.dp

@Composable
private fun RowMenuItem(action: FfiTransferAction, enabled: Boolean, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val face = face(action)
    val deletes = action == FfiTransferAction.DISCARD
    Row(
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .alpha(if (enabled) 1f else 0.5f)
            .heightIn(min = 48.dp)
            .padding(horizontal = 10.dp, vertical = if (face.hint == null) 14.dp else 10.dp),
    ) {
        Icon(
            imageVector = face.icon,
            contentDescription = null,
            tint = if (deletes) colors.crimsonText else colors.textSecondary,
            modifier = Modifier.size(20.dp),
        )
        Column {
            Text(
                text = stringResource(face.label),
                style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp),
                color = if (deletes) colors.crimsonText else colors.textPrimary,
            )
            face.hint?.let {
                Text(
                    text = stringResource(it),
                    style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 17.sp),
                    color = colors.textSecondary,
                )
            }
        }
    }
}
