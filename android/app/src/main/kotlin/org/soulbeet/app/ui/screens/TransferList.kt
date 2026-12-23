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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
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
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.focusTarget
import androidx.compose.ui.focus.onFocusChanged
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
import androidx.compose.ui.semantics.focused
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
import kotlin.math.ceil
import kotlin.math.roundToInt
import org.soulbeet.app.MatchPickerUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.TransferRequest
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiCheckOffer
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiLookEnd
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferNote
import org.soulbeet.core.FfiTransferProblem
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferState

/** From this width on, the main button of a row fits beside its text. */
private val WideList = 560.dp

/** What the end of a row, or of a song, leaves to its text before it gives up its words. */
private val LeadWidth = 160.dp
private val SongWidth = 128.dp

/** What is seen ends as far from the right edge of a card as it starts from the left one, and so do its lines. */
private fun cardMargin(isWide: Boolean): Dp = if (isWide) 16.dp else 14.dp

/** What is open, and what the server was asked, beside the downloads themselves. */
internal class TransferListState(
    val matchPicker: MatchPickerUiState? = null,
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
    val closeMatches: () -> Unit,
    val import: (item: String, choice: FfiImportChoice) -> Unit,
    /** Looks for these in the library again. */
    val checkLibrary: (items: List<String>) -> Unit,
    /** By the group, or by the item of a song in one. */
    val showDetails: (id: String) -> Unit,
    val showSongs: (groupId: String, show: Boolean) -> Unit,
)

/** [song] is the one in [group] whose own menu asks for it. */
private fun TransferListActions.start(
    action: FfiTransferAction,
    group: FfiTransferGroup,
    song: FfiTransferItem? = null,
) {
    val kept = if (song == null) group.keptItem else song.item
    when (action) {
        FfiTransferAction.TRY_AGAIN, FfiTransferAction.MATCH_AGAIN -> kept?.let { import(it, FfiImportChoice.Auto) }
        FfiTransferAction.CHOOSE_MATCH -> kept?.let(findMatches)
        FfiTransferAction.CURRENT_TAGS -> kept?.let { import(it, FfiImportChoice.AsIs) }
        FfiTransferAction.CHECK_LIBRARY -> group.check?.let { checkLibrary(it.items) }
        FfiTransferAction.STOP_DOWNLOADS -> stop(song?.let(::listOf) ?: group.items.filter { it.canCancel })
        FfiTransferAction.DETAILS -> showDetails(song?.item ?: group.groupId)
        FfiTransferAction.REMOVE_FROM_LIST -> remove(song?.let { listOf(it.item) } ?: group.removable)
        FfiTransferAction.DISCARD -> kept?.let { reviewDiscard(it, group.title) }
        // Picked in Search.
        FfiTransferAction.PICK_SOURCE -> {}
    }
}

/** The row with the focus, or whose button was tapped last, while its song misses in the library. */
private class FocusedMiss {
    var groupId by mutableStateOf<String?>(null)
}

/** Whether another look at the library for the songs of the group is on its way. */
private val FfiTransferGroup.isChecking: Boolean
    get() = check?.offer == FfiCheckOffer.ASKED || check?.offer == FfiCheckOffer.RUNNING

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
    // A song that was found leaves its section with the button that asked. The heading takes the
    // focus: where another misses still that one, else the one it went to.
    val focused = remember { FocusedMiss() }
    val misses = groups.filter { it.section == FfiTransferSection.NEEDS_ATTENTION }
    val left = focused.groupId?.takeIf { id -> misses.none { it.groupId == id } }
    val headingNext = left?.let { id -> (misses.firstOrNull() ?: groups.find { it.groupId == id })?.section }
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val listWidth = maxWidth
        val isWide = listWidth >= WideList
        Column(verticalArrangement = Arrangement.spacedBy(if (isWide) 32.dp else 28.dp)) {
            FfiTransferSection.entries.forEach { section ->
                val rows = groups.withIndex().filter { it.value.section == section }
                if (rows.isEmpty()) return@forEach
                // With what it remembers, also when a section above it comes or goes.
                key(section) {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        SectionHeading(
                            section = section,
                            missing = rows.sumOf { it.value.check?.missing?.toInt() ?: 0 },
                            focus = takesFocus(section == headingNext) { focused.groupId = null },
                            onClearHistory = actions.clearHistory,
                        )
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
                                            if (nth > 0) CardLine(isWide)
                                            key(group.groupId) {
                                                val isMiss = section == FfiTransferSection.NEEDS_ATTENTION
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
                                                    onAction = { action, song ->
                                                        // A finger gives no focus to what it taps.
                                                        val staysHere = action == FfiTransferAction.CHECK_LIBRARY ||
                                                            focused.groupId == group.groupId
                                                        focused.groupId = group.groupId.takeIf { isMiss && staysHere }
                                                        actions.start(action, group, song)
                                                    },
                                                    modifier = Modifier
                                                        .focusRequester(focus)
                                                        .onFocusChanged {
                                                            when {
                                                                it.hasFocus ->
                                                                    focused.groupId = group.groupId.takeIf { isMiss }
                                                                focused.groupId == group.groupId ->
                                                                    focused.groupId = null
                                                            }
                                                        }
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
}

private fun <T> shareCards(rows: List<T>, shares: (T) -> Boolean): List<List<T>> =
    rows.fold(mutableListOf<MutableList<T>>()) { cards, row ->
        val last = cards.lastOrNull()
        if (last != null && shares(last.last()) && shares(row)) last += row else cards += mutableListOf(row)
        cards
    }

@Composable
private fun CardLine(isWide: Boolean) = HorizontalDivider(
    color = LocalSoulbeetColors.current.borderSubtle,
    modifier = Modifier.padding(horizontal = cardMargin(isWide)),
)

private enum class FocusTurn { NONE, NEXT, HELD }

/** For what is not pressed: it takes the focus once when it [isNext], and does not scroll to itself. */
@Composable
private fun takesFocus(isNext: Boolean, onTaken: () -> Unit): Modifier {
    val focus = remember { FocusRequester() }
    // The keyboard passes over it otherwise.
    var turn by remember { mutableStateOf(FocusTurn.NONE) }
    if (isNext && turn == FocusTurn.NONE) turn = FocusTurn.NEXT
    LaunchedEffect(turn) { if (turn == FocusTurn.NEXT) focus.requestFocusIfPresent() }
    return Modifier
        .focusRequester(focus)
        .onFocusChanged {
            if (it.isFocused) {
                turn = FocusTurn.HELD
                onTaken()
            } else if (turn == FocusTurn.HELD) {
                turn = FocusTurn.NONE
            }
        }
        .focusProperties { canFocus = turn != FocusTurn.NONE }
        .semantics { if (turn != FocusTurn.NONE) focused = turn == FocusTurn.HELD }
        .focusTarget()
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SectionHeading(
    section: FfiTransferSection,
    /** Its songs that do not show in the library. */
    missing: Int,
    /** Of its words. */
    focus: Modifier,
    onClearHistory: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val title = when (section) {
        FfiTransferSection.NEEDS_SOURCE -> R.string.downloads_needs_source
        FfiTransferSection.NEEDS_MATCH -> R.string.downloads_state_needs_match
        FfiTransferSection.NEEDS_ATTENTION -> R.string.activity_badge_attention
        FfiTransferSection.FAILED -> R.string.downloads_state_failed
        FfiTransferSection.IN_PROGRESS -> R.string.downloads_state_in_progress
        FfiTransferSection.COMPLETED -> R.string.downloads_state_completed
    }
    val hint = when (section) {
        FfiTransferSection.NEEDS_SOURCE -> stringResource(R.string.downloads_needs_source_hint)
        FfiTransferSection.NEEDS_MATCH -> stringResource(R.string.downloads_needs_match_hint)
        FfiTransferSection.NEEDS_ATTENTION ->
            stringResource(
                if (missing == 1) R.string.downloads_song_not_listed_hint else R.string.downloads_songs_not_listed_hint,
            )
        FfiTransferSection.COMPLETED -> stringResource(R.string.downloads_clear_history_hint)
        FfiTransferSection.FAILED, FfiTransferSection.IN_PROGRESS -> null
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
                    FfiTransferSection.NEEDS_SOURCE,
                    FfiTransferSection.NEEDS_MATCH,
                    FfiTransferSection.NEEDS_ATTENTION,
                    -> Triple(Icons.Outlined.WarningAmber, colors.gold, 0.75.dp)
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
                    modifier = focus.semantics { heading() },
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
                        .heldAfterMoves(rememberHold())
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
        hint?.let { Text(text = it, style = type.bodySm, color = colors.textSecondary) }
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
    FfiTransferAction.CHECK_LIBRARY -> ActionFace(R.string.downloads_check_library, Icons.Outlined.Refresh)
    FfiTransferAction.STOP_DOWNLOADS -> ActionFace(R.string.downloads_cancel_album, Icons.Outlined.Close)
    FfiTransferAction.DETAILS -> ActionFace(R.string.downloads_diag_details, Icons.Outlined.Info)
    FfiTransferAction.REMOVE_FROM_LIST -> ActionFace(R.string.downloads_dismiss, Icons.Outlined.Close)
    FfiTransferAction.DISCARD ->
        ActionFace(R.string.downloads_discard_files, Icons.Outlined.DeleteOutline, R.string.downloads_discard_files_hint)
}

/** What a card says of what was asked of it last. */
private class RowTold(group: FfiTransferGroup, refusals: Map<String, TransferRefusal>) {
    private val all = TransferRefusal.allOf(group, refusals)

    /** Whether its own button looks for the songs that miss. */
    val looksHere = group.main == FfiTransferAction.CHECK_LIBRARY
    private val check = group.check?.takeIf { it.offer == FfiCheckOffer.READY }

    /** Why the last look for them was refused, or else how it ended. */
    val lookRefusal = check?.let { all.values.find { it.asked == TransferRequest.CHECK_LIBRARY } }
    val lookEnd = check?.ended
    val isLookTold = lookRefusal != null || lookEnd != null

    /** Why something else was refused. */
    val refusal = all.entries.find { (item, refusal) ->
        when (refusal.asked) {
            TransferRequest.IMPORT -> item == group.keptItem
            else -> refusal.asked != TransferRequest.CHECK_LIBRARY
        }
    }?.value

    /** Why what was asked of the song itself was refused. */
    fun refusalOf(song: FfiTransferItem) = all[song.item]?.takeIf { it != refusal }

    /** How the look went stands where it was asked for: under the button, or under each song it is about. */
    fun isToldOf(song: FfiTransferItem): Boolean = when {
        song.menu.isEmpty() -> false
        song.state == FfiTransferState.NEEDS_ATTENTION -> !looksHere && isLookTold
        else -> refusalOf(song) != null
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TransferRow(
    group: FfiTransferGroup,
    state: TransferListState,
    listWidth: Dp,
    actions: TransferListActions,
    /** With the song whose own menu asks for it. */
    onAction: (FfiTransferAction, song: FfiTransferItem?) -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val line = type.bodySm.inLinesOf(19.5.sp)
    val matchPicker = state.matchPicker?.takeIf { it.itemKey == group.keptItem }
    val choices = matchPicker?.choices
    val songsOpen = group.isAlbum && group.groupId in state.openAlbums
    val isWide = listWidth >= WideList
    val margin = cardMargin(isWide)
    val rowWidth = listWidth - margin * 2
    // After the words, so that a mark on a line of its own starts at the edge.
    val markGap = if (group.lossyService != null) 4.dp else 0.dp
    // While its matches load or show, the button is about them.
    val main = group.main?.let {
        if (matchPicker != null) FfiTransferAction.CHOOSE_MATCH else it
    }
    val menu = group.menu.filter { it != main }
    // The words go under the artist where they would take the room of the title.
    val ending = group.ending?.let { state -> endingText(state)?.let { stringResource(it) } }
    val mark = if (group.ending in Listed) EndMark.CHECK else EndMark.NONE
    val dots = if (menu.isEmpty()) 0.dp else dotsWidth(margin)
    val endWidth = ending?.let { endWidth(it, mark) } ?: 0.dp
    val endingFits = endWidth <= rowWidth - LeadWidth - dots
    val notes = group.notes.map { noteText(it) }
        .let { all -> all.mapIndexed { nth, note -> if (nth < all.lastIndex) "$note\u00a0·" else note } }
    val beside = dots + when {
        ending != null -> if (endingFits) endWidth else mark.width
        group.section == FfiTransferSection.IN_PROGRESS -> RingSize + 12.dp
        else -> 0.dp
    }
    val wordsFit = isWide ||
        longestWord(listOfNotNull(ending.takeIf { !endingFits }) + notes) <= rowWidth - 56.dp - beside
    val words: @Composable () -> Unit = {
        if (ending != null && !endingFits) Text(ending, style = line, color = mark.toneBelow())
        // A part that does not fit goes to the next line as a whole.
        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            notes.forEach { Text(it, style = line, color = colors.textPrimary) }
        }
    }
    val stoppable = group.items.filter { it.canCancel }
    val isStopping = stoppable.isNotEmpty() && stoppable.all { it.item in state.stopping }
    val told = RowTold(group, state.refusals)
    val looked = told.lookRefusal?.let { RowNotice(it.reason) } ?: told.lookEnd?.let { lookNotice(it) }
    val refusal = told.refusal
    // Why an import was refused stands beside the buttons that asked for it.
    val isBeside = choices != null && refusal?.asked == TransferRequest.IMPORT
    val button: (@Composable (Modifier) -> Unit)? = group.main?.let { action ->
        { width ->
            MainButton(
                action = action,
                title = group.title,
                isKept = group.keptItem != null,
                isFinding = matchPicker != null && choices == null,
                isOpen = choices != null,
                isImporting = group.importSent,
                isChecking = group.isChecking,
                sharesWidth = isWide,
                width = rowWidth,
                onClick = { if (choices != null) actions.closeMatches() else onAction(action, null) },
                modifier = width,
            )
        }
    }

    Column(modifier.fillMaxWidth()) {
        Column(Modifier.padding(horizontal = margin, vertical = 14.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier
                        .weight(1f)
                        .heldAfterMoves(rememberHold())
                        .then(
                            when {
                                group.isAlbum -> Modifier.opensSongs(songsOpen) {
                                    actions.showSongs(group.groupId, it)
                                }
                                group.opensDetails -> Modifier
                                    .clip(SoulbeetShapes.sm)
                                    .clickable(role = Role.Button) { onAction(FfiTransferAction.DETAILS, null) }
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
                                val artist = if (group.isAlbum) "${group.artist}\u00a0·" else group.artist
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
                        if (wordsFit) words()
                    }
                }
                if (isWide) button?.invoke(Modifier)
                when {
                    ending != null -> EndWords(ending, mark, endingFits)
                    group.section == FfiTransferSection.IN_PROGRESS ->
                        RowProgress(group, isStopping) { onAction(FfiTransferAction.STOP_DOWNLOADS, null) }
                }
                RowMenu(
                    title = group.title,
                    menu = menu,
                    sent = if (isStopping) FfiTransferAction.STOP_DOWNLOADS else null,
                    margin = margin,
                ) { onAction(it, null) }
            }
            if (!wordsFit) words()
            if (!isWide && button != null) {
                Spacer(Modifier.size(14.dp))
                button(Modifier.fillMaxWidth())
            }
            // In a wide row it starts where the text does.
            val below = Modifier.padding(start = if (isWide) 56.dp else 0.dp, top = 10.dp)
            if (refusal != null && !isBeside) TransferReason(refusal.reason, below)
            if (told.looksHere) looked?.let { TransferReason(it.text, below, isQuiet = it.isQuiet) }
        }
        if (matchPicker != null && choices != null) {
            CardLine(isWide)
            MatchPickerSection(
                choices = choices,
                busy = group.importSent,
                refusal = refusal?.reason?.takeIf { isBeside },
                onChoose = { choice -> actions.import(matchPicker.itemKey, choice) },
            )
        }
        if (songsOpen) {
            CardLine(isWide)
            Column(Modifier.padding(horizontal = margin, vertical = 4.dp)) {
                val firstTold = group.items.find { it.state == FfiTransferState.NEEDS_ATTENTION && told.isToldOf(it) }
                group.items.forEach { item ->
                    val isMissing = item.state == FfiTransferState.NEEDS_ATTENTION
                    key(item.item) {
                        SongRow(
                            item = item,
                            width = rowWidth,
                            margin = margin,
                            isStopping = item.item in state.stopping,
                            notice = when {
                                !told.isToldOf(item) -> null
                                isMissing -> looked
                                else -> told.refusalOf(item)?.let { RowNotice(it.reason) }
                            },
                            // One look was for all that miss.
                            saysNotice = !isMissing || item == firstTold,
                            onStop = { onAction(FfiTransferAction.STOP_DOWNLOADS, item) },
                            onPick = { onAction(it, item) },
                        )
                    }
                }
            }
        }
    }
}

/** The first and the last line are as high as those between them. */
private fun TextStyle.inLinesOf(height: TextUnit) = copy(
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

/** Why the server refused what was asked, or [isQuiet]ly how it went. Read out as it comes, if it [isSaid]. */
@Composable
internal fun TransferReason(
    reason: String,
    modifier: Modifier = Modifier,
    isQuiet: Boolean = false,
    isSaid: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    Text(
        text = reason,
        style = LocalSoulbeetTypography.current.bodySm,
        color = if (isQuiet) colors.textSecondary else colors.crimsonText,
        modifier = modifier.semantics { if (isSaid) liveRegion = LiveRegionMode.Polite },
    )
}

private class RowNotice(val text: String, val isQuiet: Boolean = false)

@Composable
private fun lookNotice(end: FfiLookEnd): RowNotice = when (end) {
    FfiLookEnd.NOT_THERE -> RowNotice(stringResource(R.string.downloads_still_not_listed), isQuiet = true)
    FfiLookEnd.NO_ANSWER -> RowNotice(stringResource(R.string.downloads_library_no_answer))
    FfiLookEnd.FAILED -> RowNotice(stringResource(R.string.errors_try_again))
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

/** What the main buttons of a list say besides what they say while they wait. */
private val MainActions = listOf(
    FfiTransferAction.CHOOSE_MATCH,
    FfiTransferAction.PICK_SOURCE,
    FfiTransferAction.TRY_AGAIN,
    FfiTransferAction.CHECK_LIBRARY,
    FfiTransferAction.REMOVE_FROM_LIST,
)

@Composable
private fun MainButton(
    action: FfiTransferAction,
    title: String,
    isKept: Boolean,
    isFinding: Boolean,
    isOpen: Boolean,
    isImporting: Boolean,
    isChecking: Boolean,
    /** As wide as the longest word of all of them, so that those of a wide list start on one line. */
    sharesWidth: Boolean,
    /** What it has where it does not. */
    width: Dp,
    onClick: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val looks = action == FfiTransferAction.CHECK_LIBRARY
    val isBusy = isFinding || isImporting || (looks && isChecking)
    val word = stringResource(face(action).label)
    val checking = stringResource(R.string.downloads_checking_library)
    val finding = stringResource(R.string.downloads_finding_matches)
    val importing = stringResource(R.string.downloads_importing)
    val hide = stringResource(R.string.downloads_hide_matches)
    val label = when {
        looks -> if (isChecking) checking else word
        isImporting -> importing
        isOpen -> hide
        isFinding -> finding
        else -> word
    }
    val style = type.body.copy(fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
    val asks = looks || action == FfiTransferAction.CHOOSE_MATCH || action == FfiTransferAction.PICK_SOURCE
    val isGold = asks && !isOpen
    Button(
        // It keeps its colours, and the focus, while it waits.
        onClick = { if (!isBusy) onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = if (isGold) colors.gold else colors.surfaceHigh,
            contentColor = if (isGold) colors.sunken else colors.textPrimary,
        ),
        border = if (isGold) null else BorderStroke(1.dp, colors.borderDefault),
        contentPadding = PaddingValues(horizontal = ButtonPadding, vertical = 8.dp),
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
            val opens = isKept && !looks
            val words = if (sharesWidth) MainActions.map { stringResource(face(it).label) } else listOf(word)
            ChangingWords(words, now(word), style = style)
            val waits = when {
                sharesWidth -> listOf(finding, importing, checking)
                looks -> listOf(checking)
                opens -> listOf(finding, importing)
                else -> emptyList()
            }
            // Large letters take the room of what turns beside them.
            val turns = sharesWidth || longestWord(waits, style) + 26.dp <= width - ButtonPadding * 2
            for (wait in waits) ChangingWords(listOf(wait), now(wait), working = wait.takeIf { turns }, style = style)
            if (sharesWidth || opens) {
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

/** Nothing for a download that is over without a word on whether the library shows it. */
@Composable
private fun RowProgress(group: FfiTransferGroup, isStopping: Boolean, onStop: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    if (group.items.any { it.canCancel }) {
        StopButton(
            percent = group.percent.toInt(),
            action = if (group.isAlbum) R.string.downloads_cancel_album else R.string.downloads_cancel_download,
            title = group.title,
            isStopping = isStopping,
            onClick = onStop,
        )
    } else if (group.activeCount > 0u) {
        // As large as the ring before it, which it follows.
        CircularProgressIndicator(
            color = colors.accentText,
            trackColor = colors.surfaceHighest,
            strokeWidth = RingStroke,
            modifier = Modifier.size(RingSize),
        )
    }
}

/** What [label] takes at the end of a row on one line, with its [mark] and the gap before them. */
@Composable
private fun endWidth(label: String, mark: EndMark): Dp {
    val style = LocalSoulbeetTypography.current.bodySm
    val words = rememberTextMeasurer().measure(label, style, softWrap = false).size.width
    val beside = if (mark == EndMark.NONE) 12.dp else mark.width + MarkGap
    return with(LocalDensity.current) { words.toDp() } + beside
}

/** What a line needs, so that no word of [texts] breaks. */
@Composable
private fun longestWord(texts: List<String>, style: TextStyle = LocalSoulbeetTypography.current.bodySm): Dp {
    val measurer = rememberTextMeasurer()
    val widest = texts.maxOfOrNull { measurer.measure(it, style).multiParagraph.minIntrinsicWidth } ?: 0f
    return with(LocalDensity.current) { ceil(widest).toDp() }
}

private val ButtonPadding = 20.dp
private val MarkSize = 16.dp
private val MarkGap = 6.dp

/** What stands before the words at the end of a row or a song. */
private enum class EndMark(
    /** How far it ends inside its icon. */
    val inset: Dp,
) {
    NONE(0.dp),

    /** The library has it. */
    CHECK(2.dp),
    ALERT(1.33.dp),
    ;

    /** With the gap before it. */
    val width: Dp get() = if (this == NONE) 0.dp else MarkSize + 12.dp

    /** Of the words under the title, where the mark stays behind. */
    @Composable
    fun toneBelow(): Color = when (this) {
        NONE -> LocalSoulbeetColors.current.textSecondary
        CHECK -> LocalSoulbeetColors.current.textPrimary
        ALERT -> LocalSoulbeetColors.current.crimsonText
    }
}

/** What the library shows, now or since before the download. */
private val Listed = setOf(FfiTransferState.IN_LIBRARY, FfiTransferState.ALREADY_IN_LIBRARY)

/** Only the mark stays where the words do not fit. They stand under the title then. */
@Composable
private fun EndWords(label: String, mark: EndMark, wordsFit: Boolean) {
    val colors = LocalSoulbeetColors.current
    val tone = when (mark) {
        EndMark.NONE -> colors.textSecondary
        EndMark.CHECK -> colors.leafText
        EndMark.ALERT -> colors.crimsonText
    }
    if (mark == EndMark.NONE && !wordsFit) return
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(MarkGap),
    ) {
        if (mark != EndMark.NONE) {
            Icon(
                imageVector = if (mark == EndMark.CHECK) Icons.Outlined.Check else Icons.Outlined.ErrorOutline,
                contentDescription = null,
                tint = tone,
                modifier = Modifier
                    .offset(x = if (wordsFit) 0.dp else mark.inset)
                    .size(MarkSize),
            )
        }
        if (wordsFit) Text(label, style = LocalSoulbeetTypography.current.bodySm, color = tone, softWrap = false)
    }
}

/** A target is 48 dp high and the tile beside it 44. It must not make the row higher. */
private val TargetReach = 2.dp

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
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    IconButton(
        // It keeps its colours, and the focus, while it waits.
        onClick = { if (!isStopping) onClick() },
        modifier = Modifier
            .reachesOver(start = 6.dp, end = 6.dp, vertical = TargetReach)
            .heldAfterMoves(rememberHold())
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

private class DotsFocus {
    var isHeld by mutableStateOf(false)
}

@Composable
private fun SongRow(
    item: FfiTransferItem,
    width: Dp,
    margin: Dp,
    isStopping: Boolean,
    notice: RowNotice?,
    saysNotice: Boolean,
    onStop: () -> Unit,
    onPick: (FfiTransferAction) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val status = songStatus(item)
    val mark = when {
        item.state in Listed -> EndMark.CHECK
        item.state == FfiTransferState.FAILED && !item.importSent -> EndMark.ALERT
        else -> EndMark.NONE
    }
    val ring = if (item.canCancel) RingSize + 12.dp else 0.dp
    val dots = if (item.menu.isEmpty()) 0.dp else dotsWidth(margin)
    val endWidth = endWidth(status, mark)
    val statusFits = endWidth <= width - SongWidth - ring - dots
    val problem = item.problem?.let { stringResource(problemText(it)) }
    val wordsFit = longestWord(listOfNotNull(status.takeIf { !statusFits }, problem, notice?.text)) <=
        width - ring - dots - (if (statusFits) endWidth else mark.width)
    val words: @Composable () -> Unit = {
        val line = type.bodySm.inLinesOf(19.5.sp)
        if (!statusFits) Text(status, style = line, color = mark.toneBelow())
        problem?.let { Text(it, style = line, color = colors.textSecondary) }
        notice?.let { TransferReason(it.text, isQuiet = it.isQuiet, isSaid = saysNotice) }
    }
    // Its dots leave with the last thing they offered.
    val dotsFocus = remember { DotsFocus() }
    val title = takesFocus(isNext = dotsFocus.isHeld && item.menu.isEmpty()) { dotsFocus.isHeld = false }
    Column(
        verticalArrangement = Arrangement.Center,
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .padding(vertical = 4.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(Modifier.weight(1f)) {
                Text(
                    text = item.title,
                    style = type.body.copy(fontWeight = FontWeight.Normal, fontSize = 14.sp),
                    color = colors.textPrimary,
                    modifier = title,
                )
                if (wordsFit) words()
            }
            EndWords(status, mark, statusFits)
            if (item.canCancel) {
                StopButton(
                    percent = item.percent(),
                    action = R.string.downloads_cancel_download,
                    title = item.title,
                    isStopping = isStopping,
                    onClick = onStop,
                )
            }
            RowMenu(
                title = item.title,
                menu = item.menu,
                sent = when {
                    item.importSent -> FfiTransferAction.TRY_AGAIN
                    item.isChecking -> FfiTransferAction.CHECK_LIBRARY
                    else -> null
                },
                margin = margin,
                onFocused = { dotsFocus.isHeld = it },
                onPick = onPick,
            )
        }
        if (!wordsFit) words()
    }
}

private fun FfiTransferItem.percent(): Int = progress.roundToInt().coerceIn(0, 100)

@Composable
private fun songStatus(item: FfiTransferItem): String = when (item.state) {
    FfiTransferState.QUEUED -> stringResource(R.string.downloads_state_queued)
    FfiTransferState.DOWNLOADING -> stringResource(R.string.downloads_percent, item.percent().toString())
    FfiTransferState.WAITING -> stringResource(R.string.downloads_state_waiting)
    FfiTransferState.ORGANIZING -> stringResource(R.string.downloads_state_organizing)
    FfiTransferState.ADDING -> stringResource(R.string.downloads_adding_to_library)
    FfiTransferState.IN_LIBRARY -> stringResource(R.string.downloads_state_in_library)
    FfiTransferState.ALREADY_IN_LIBRARY -> stringResource(R.string.downloads_state_already_in_library)
    FfiTransferState.IMPORTED -> stringResource(R.string.downloads_state_imported)
    FfiTransferState.NEEDS_MATCH -> stringResource(R.string.downloads_state_needs_match)
    FfiTransferState.NEEDS_ATTENTION -> stringResource(
        if (item.isChecking) R.string.downloads_checking_library else R.string.activity_badge_attention,
    )
    FfiTransferState.FAILED -> stringResource(
        if (item.importSent) R.string.downloads_importing else R.string.downloads_state_failed,
    )
    FfiTransferState.CANCELLED -> stringResource(R.string.downloads_state_cancelled)
}

/** What a row that is over says at its end. */
@StringRes
private fun endingText(state: FfiTransferState): Int? = when (state) {
    FfiTransferState.IN_LIBRARY -> R.string.downloads_state_in_library
    FfiTransferState.ALREADY_IN_LIBRARY -> R.string.downloads_state_already_in_library
    FfiTransferState.IMPORTED -> R.string.downloads_state_imported
    FfiTransferState.CANCELLED -> R.string.downloads_state_cancelled
    else -> null
}

@Composable
private fun noteText(note: FfiTransferNote): String = when (note) {
    is FfiTransferNote.Problem -> stringResource(problemText(note.problem))
    is FfiTransferNote.NeedAttention -> songCount(R.plurals.downloads_need_attention, note.songs)
    is FfiTransferNote.AlreadyIn -> stringResource(R.string.downloads_already_in, note.songs.toInt())
    is FfiTransferNote.ImportedSongs -> stringResource(R.string.activity_count_imported, note.songs.toInt())
    is FfiTransferNote.StillDownloading -> stringResource(R.string.downloads_still_downloading, note.songs.toInt())
    is FfiTransferNote.AddingSongs -> songCount(R.plurals.downloads_adding_count, note.songs)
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
    FfiTransferNote.Organizing -> stringResource(R.string.downloads_state_organizing)
    FfiTransferNote.Adding -> stringResource(R.string.downloads_adding_to_library)
    FfiTransferNote.Imported -> stringResource(R.string.downloads_state_imported)
    FfiTransferNote.CheckNeedsUpdate -> stringResource(R.string.downloads_check_needs_update)
    FfiTransferNote.CheckGone -> stringResource(R.string.downloads_check_gone)
}

@Composable
private fun songCount(@PluralsRes words: Int, songs: UInt): String =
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
    FfiTransferProblem.ADDED_WITH_PROBLEM -> R.string.downloads_problem_added_with_problem
    FfiTransferProblem.ALREADY_OWNED -> R.string.downloads_problem_already_owned
    FfiTransferProblem.NOT_FOUND -> R.string.downloads_problem_not_found
}

/**
 * The dots, not their target, end where the text of other rows does. The target stays inside the card.
 * Nothing without a menu, once that is closed.
 */
@Composable
private fun RowMenu(
    title: String,
    menu: List<FfiTransferAction>,
    /** What the server was asked for already. */
    sent: FfiTransferAction?,
    margin: Dp,
    onFocused: (Boolean) -> Unit = {},
    onPick: (FfiTransferAction) -> Unit,
) {
    // What it was opened with.
    var opened by remember { mutableStateOf<List<FfiTransferAction>?>(null) }
    val entries = opened?.let { openMenu(it, menu) }
    if (menu.isEmpty() && entries == null) return
    val colors = LocalSoulbeetColors.current
    val touches = remember { MutableInteractionSource() }
    val hold = rememberHold()
    val expanded = entries != null
    Box(Modifier.reachesOver(start = 12.dp, end = margin, vertical = TargetReach)) {
        Box(
            contentAlignment = Alignment.CenterEnd,
            modifier = Modifier
                .heldAfterMoves(hold)
                .size(48.dp)
                .onFocusChanged { onFocused(it.isFocused) }
                .clickable(interactionSource = touches, indication = null, role = Role.Button) { opened = menu },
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
        if (entries != null) {
            val density = LocalDensity.current
            Popup(
                popupPositionProvider = remember(margin, density) {
                    with(density) { MenuPlace(end = margin.roundToPx(), gap = 4.dp.roundToPx()) }
                },
                onDismissRequest = { opened = null },
                properties = PopupProperties(focusable = true),
            ) {
                Surface(
                    color = colors.surfaceHigh,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    shadowElevation = 8.dp,
                    modifier = Modifier.width(280.dp).passedOver(hold),
                ) {
                    Column(Modifier.verticalScroll(rememberScrollState()).padding(5.dp)) {
                        entries.forEach { (action, isOffered) ->
                            if (action == FfiTransferAction.DISCARD && entries.size > 1) {
                                HorizontalDivider(
                                    color = colors.borderDefault,
                                    modifier = Modifier.padding(vertical = 6.dp),
                                )
                            }
                            RowMenuItem(action, enabled = isOffered && action != sent) {
                                opened = null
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

/** What the dots take from their row, with the gap before them. */
private fun dotsWidth(margin: Dp): Dp = 48.dp - margin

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
