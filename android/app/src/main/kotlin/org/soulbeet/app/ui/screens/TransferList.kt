package org.soulbeet.app.ui.screens

import androidx.annotation.PluralsRes
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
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
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.automirrored.outlined.QueueMusic
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Edit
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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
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
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.focusTarget
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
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
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Locale
import kotlin.math.ceil
import kotlin.math.roundToInt
import org.soulbeet.app.R
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchPickerUiState
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.TransferRequest
import org.soulbeet.app.data.allowsChanges
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.DotsMenu
import org.soulbeet.app.ui.components.MenuDivider
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.MenuTone
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiCheckOffer
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiLookEnd
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferNote
import org.soulbeet.core.FfiTransferProblem
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferState
import org.soulbeet.core.FfiWaiting

/** From this width on, the main button of a row fits beside its text. */
internal val WideList = 560.dp

/** What the end of a row, or of a song, leaves to its text before it gives up its words. */
private val LeadWidth = 160.dp
private val SongWidth = 128.dp

/** What is seen ends as far from the right edge of a card as it starts from the left one, and so do its lines. */
internal fun cardMargin(isWide: Boolean): Dp = if (isWide) 16.dp else 14.dp

/** What is open, and what the server was asked, beside the downloads themselves. */
internal class TransferListState(
    /** How far the list can be trusted. An old one changes nothing. */
    val freshness: FfiFreshness = FfiFreshness.LIVE,
    /** By the item of the kept import. */
    val matchPickers: Map<String, MatchPickerUiState> = emptyMap(),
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
    /** For what waits for a source. */
    val pickSource: (FfiWaiting) -> Unit,
    val askAgain: (FfiWaiting) -> Unit,
    val dismissWaiting: (FfiWaiting) -> Unit,
    val reviewDiscard: (item: String, title: String) -> Unit,
    val findMatches: (item: String) -> Unit,
    val closeMatches: (item: String) -> Unit,
    val editMatches: (item: String, change: (MatchDraft) -> MatchDraft) -> Unit,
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
    group.waiting?.let { waiting ->
        return when (action) {
            FfiTransferAction.PICK_SOURCE -> pickSource(waiting)
            FfiTransferAction.TRY_AGAIN -> askAgain(waiting)
            FfiTransferAction.REMOVE_FROM_LIST -> dismissWaiting(waiting)
            FfiTransferAction.DETAILS -> showDetails(group.groupId)
            else -> Unit
        }
    }
    when (action) {
        FfiTransferAction.TRY_AGAIN, FfiTransferAction.MATCH_AGAIN -> kept?.let { import(it, FfiImportChoice.Auto) }
        // The matches open together with the tags to type.
        FfiTransferAction.CHOOSE_MATCH, FfiTransferAction.EDIT_TAGS -> kept?.let(findMatches)
        FfiTransferAction.CURRENT_TAGS -> kept?.let { import(it, FfiImportChoice.AsIs) }
        FfiTransferAction.CHECK_LIBRARY -> group.check?.let { checkLibrary(it.items) }
        FfiTransferAction.STOP_DOWNLOADS -> stop(song?.let(::listOf) ?: group.items.filter { it.canCancel })
        FfiTransferAction.DETAILS -> showDetails(song?.item ?: group.groupId)
        FfiTransferAction.REMOVE_FROM_LIST -> remove(song?.let { listOf(it.item) } ?: group.removable)
        FfiTransferAction.DISCARD -> kept?.let { reviewDiscard(it, group.title) }
        // Only what waits for a source has it.
        FfiTransferAction.PICK_SOURCE -> Unit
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
                            canClear = state.freshness.allowsChanges,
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
    canClear: Boolean,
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
                    onClick = { if (canClear) onClearHistory() },
                    shape = SoulbeetShapes.sm,
                    contentPadding = PaddingValues(horizontal = 8.dp),
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .reachesOver(start = 8.dp, end = 8.dp, vertical = ((48.dp - line) / 2).coerceAtLeast(0.dp))
                        .heldAfterMoves(rememberHold())
                        .heightIn(min = 48.dp)
                        .heldBack(!canClear),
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

/** At half strength, in its place, and said to be off. The press itself is ignored by its button. */
internal fun Modifier.heldBack(isHeld: Boolean): Modifier =
    if (isHeld) alpha(0.5f).semantics { disabled() } else this

private data class ActionFace(@StringRes val label: Int, val icon: ImageVector, @StringRes val hint: Int? = null)

private fun face(action: FfiTransferAction): ActionFace = when (action) {
    FfiTransferAction.PICK_SOURCE -> ActionFace(R.string.downloads_pick_source, Icons.Outlined.Tune)
    FfiTransferAction.TRY_AGAIN -> ActionFace(R.string.downloads_try_again, Icons.Outlined.Refresh)
    FfiTransferAction.MATCH_AGAIN ->
        ActionFace(R.string.downloads_match_again, Icons.Outlined.Refresh, R.string.downloads_match_again_hint)
    FfiTransferAction.CHOOSE_MATCH ->
        ActionFace(R.string.downloads_choose_match, Icons.AutoMirrored.Outlined.QueueMusic)
    FfiTransferAction.EDIT_TAGS -> ActionFace(R.string.downloads_picker_edit_tags, Icons.Outlined.Edit)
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

/** What imports the kept download of a card, or starts to. */
private val Imports = setOf(
    FfiTransferAction.TRY_AGAIN,
    FfiTransferAction.MATCH_AGAIN,
    FfiTransferAction.CHOOSE_MATCH,
    FfiTransferAction.EDIT_TAGS,
    FfiTransferAction.CURRENT_TAGS,
)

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

    val notStopped = all.values.find { it.asked == TransferRequest.STOP }

    /** Why its matches did not load, or it was not imported. */
    val notImported = all[group.keptItem]
        ?.takeIf { it.asked == TransferRequest.FIND_MATCHES || it.asked == TransferRequest.IMPORT }

    /** Why what was asked of the song itself was refused. */
    fun refusalOf(song: FfiTransferItem) = all[song.item]?.takeIf { it != notStopped && it != notImported }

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
    val kept = group.keptItem
    val matchPicker = kept?.let { state.matchPickers[it] }
    val isFinding = matchPicker?.isFinding == true
    val openDraft = matchPicker?.draft?.takeIf { matchPicker.isOpen }
    // An album that waits for a source has no songs yet.
    val hasSongs = group.isAlbum && group.items.isNotEmpty()
    val songsOpen = hasSongs && group.groupId in state.openAlbums
    val isWide = listWidth >= WideList
    val margin = cardMargin(isWide)
    val rowWidth = listWidth - margin * 2
    // After the words, so that a mark on a line of its own starts at the edge.
    val markGap = if (group.lossyService != null) 4.dp else 0.dp
    // While its matches load or show, the button is about them.
    val main = group.main?.let {
        if (isFinding || openDraft != null) FfiTransferAction.CHOOSE_MATCH else it
    }
    val menu = group.menu.filter { it != main }
    val isListOld = !state.freshness.allowsChanges
    val isMoving = group.section == FfiTransferSection.IN_PROGRESS
    // The words go under the artist where they would take the room of the title.
    val ending = group.ending?.let { state -> endingText(state)?.let { stringResource(it) } }
    val mark = if (group.ending in Listed) EndMark.CHECK else EndMark.NONE
    val dots = if (menu.isEmpty()) 0.dp else dotsWidth(margin)
    val endWidth = ending?.let { endWidth(it, mark) } ?: 0.dp
    val endingFits = endWidth <= rowWidth - LeadWidth - dots
    val notes = group.notes.map { noteText(it) }
        .let { all -> all.mapIndexed { nth, note -> if (nth < all.lastIndex) "$note\u00a0·" else note } }
    /** What each says once the list is old, or is not any more. The row keeps its height by it. */
    val twins = group.notes.map { note -> note.twin()?.let { noteText(it) } }
    val beside = dots + when {
        ending != null -> if (endingFits) endWidth else mark.width
        isMoving -> RingSize + 12.dp
        else -> 0.dp
    }
    val wordsFit = isWide ||
        longestWord(listOfNotNull(ending.takeIf { !endingFits }) + notes + twins.filterNotNull()) <= rowWidth - 56.dp - beside
    val words: @Composable () -> Unit = {
        if (ending != null && !endingFits) Text(ending, style = line, color = mark.toneBelow())
        // A part that does not fit goes to the next line as a whole.
        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            notes.forEachIndexed { nth, note ->
                Box {
                    twins[nth]?.let { Text(it, Modifier.alpha(0f).clearAndSetSemantics {}, style = line) }
                    Text(note, style = line, color = if (isListOld && isMoving) colors.textSecondary else colors.textPrimary)
                }
            }
        }
    }
    val stoppable = group.items.filter { it.canCancel }
    val isStopping = stoppable.isNotEmpty() && stoppable.all { it.item in state.stopping }
    val told = RowTold(group, state.refusals)
    val looked = told.lookRefusal?.let { RowNotice(it.reason) } ?: told.lookEnd?.let { lookNotice(it) }
    // While the picker is open, an answer to what was asked in it stands in it.
    val isInside = openDraft?.asked != null
    val wasNotStopped = isOldRefusal(told.notStopped)
    val wasNotImported = isOldRefusal(told.notImported)
    var looksFromHere by remember { mutableStateOf(false) }
    val button: (@Composable (Modifier) -> Unit)? = group.main?.let { action ->
        { width ->
            MainButton(
                action = action,
                title = group.title,
                isKept = group.keptItem != null,
                isFinding = isFinding,
                isOpen = openDraft != null,
                isImporting = group.importSent,
                isChecking = group.isChecking,
                // Hiding the matches changes nothing.
                isHeld = main in group.held && openDraft == null,
                sharesWidth = isWide,
                width = rowWidth,
                onClick = {
                    looksFromHere = action == FfiTransferAction.CHECK_LIBRARY
                    if (kept != null && openDraft != null) actions.closeMatches(kept) else onAction(action, null)
                },
                modifier = width,
            )
        }
    }

    Column(modifier.fillMaxWidth()) {
        // The picker starts with air of its own.
        val foot = if (openDraft != null) 0.dp else 14.dp
        Column(Modifier.padding(start = margin, top = 14.dp, end = margin, bottom = foot)) {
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
                                hasSongs -> Modifier.opensBelow(songsOpen) {
                                    actions.showSongs(group.groupId, it)
                                }
                                group.opensDetails -> Modifier
                                    .clip(SoulbeetShapes.sm)
                                    .clickable(role = Role.Button) { onAction(FfiTransferAction.DETAILS, null) }
                                else -> Modifier
                            },
                        ),
                ) {
                    Tile(group.isAlbum)
                    Column(Modifier.weight(1f)) {
                        Text(
                            text = group.title,
                            style = type.body.copy(fontWeight = FontWeight.SemiBold).inLinesOf(20.25.sp),
                            color = colors.textPrimary,
                        )
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            if (group.artist.isNotBlank()) {
                                val artist = if (hasSongs) "${group.artist}\u00a0·" else group.artist
                                val gap = if (hasSongs) 0.dp else markGap
                                Text(artist, Modifier.padding(end = gap), style = line, color = colors.textSecondary)
                            }
                            if (hasSongs) {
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
                    isMoving ->
                        RowProgress(group, isStopping, isListOld) { onAction(FfiTransferAction.STOP_DOWNLOADS, null) }
                }
                RowMenu(
                    title = group.title,
                    artist = group.artist,
                    menu = menu,
                    held = group.held,
                    sent = setOfNotNull(FfiTransferAction.STOP_DOWNLOADS.takeIf { isStopping }) +
                        if (group.importSent) Imports else emptySet(),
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
            told.notStopped?.let { TransferReason(it.reason, wasNotStopped, below) }
            told.notImported?.takeUnless { isInside }?.let { TransferReason(it.reason, wasNotImported, below) }
            if (told.looksHere) looked?.let { TransferReason(it.text, isOld = !looksFromHere, below, isQuiet = it.isQuiet) }
        }
        if (kept != null && openDraft != null) {
            MatchPicker(
                draft = openDraft,
                locks = PickerLocks(busy = group.importSent, heldBack = isListOld),
                isWide = isWide,
                reload = matchPicker?.reloadRefusal?.let { MatchReload(it, isLoading = isFinding) },
                refusal = told.notImported?.reason?.takeIf { isInside },
                isRefusalOld = wasNotImported,
                actions = MatchPickerActions(
                    edit = { actions.editMatches(kept, it) },
                    import = { actions.import(kept, it) },
                    loadAgain = { actions.findMatches(kept) },
                ),
                modifier = Modifier.padding(horizontal = margin),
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
                            isListOld = isListOld,
                            held = group.held,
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

@Composable
internal fun Tile(isAlbum: Boolean) {
    val colors = LocalSoulbeetColors.current
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .size(44.dp)
            .background(colors.surfaceHigh, SoulbeetShapes.sm),
    ) {
        Icon(
            imageVector = if (isAlbum) Icons.Outlined.Album else Icons.Outlined.MusicNote,
            contentDescription = null,
            tint = colors.textSecondary,
            modifier = Modifier.size(20.dp),
        )
    }
}

/** The first and the last line are as high as those between them. */
internal fun TextStyle.inLinesOf(height: TextUnit) = copy(
    lineHeight = height,
    lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
)

@Composable
internal fun LossyMark(service: String, modifier: Modifier = Modifier) {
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

/** Whether [refusal] was there already when its row came. One like that does not move the list. */
@Composable
internal fun isOldRefusal(refusal: Any?): Boolean {
    var isOld by remember { mutableStateOf(refusal != null) }
    LaunchedEffect(refusal) { if (refusal == null) isOld = false }
    return isOld
}

/**
 * Why the server refused what was asked, or [isQuiet]ly how it went. A new one comes into view, and is
 * read out as it comes, if it [isSaid].
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun TransferReason(
    reason: String,
    isOld: Boolean,
    modifier: Modifier = Modifier,
    isQuiet: Boolean = false,
    isSaid: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val view = remember { BringIntoViewRequester() }
    LaunchedEffect(reason) { if (!isOld) view.bringIntoView() }
    Text(
        text = reason,
        style = LocalSoulbeetTypography.current.bodySm,
        color = if (isQuiet) colors.textSecondary else colors.crimsonText,
        modifier = modifier.bringIntoViewRequester(view)
            .semantics { if (isSaid) liveRegion = LiveRegionMode.Polite },
    )
}

private class RowNotice(val text: String, val isQuiet: Boolean = false)

@Composable
private fun lookNotice(end: FfiLookEnd): RowNotice = when (end) {
    FfiLookEnd.NOT_THERE -> RowNotice(stringResource(R.string.downloads_still_not_listed), isQuiet = true)
    FfiLookEnd.NO_ANSWER -> RowNotice(stringResource(R.string.downloads_library_no_answer))
    FfiLookEnd.FAILED -> RowNotice(stringResource(R.string.errors_try_again))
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

internal fun Modifier.opensBelow(open: Boolean, onChange: (Boolean) -> Unit) = this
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
    FfiTransferAction.EDIT_TAGS,
    FfiTransferAction.PICK_SOURCE,
    FfiTransferAction.TRY_AGAIN,
    FfiTransferAction.CHECK_LIBRARY,
    FfiTransferAction.REMOVE_FROM_LIST,
)

/** All that the main buttons of a list say, unseen. Buttons with it in their box are as wide as the longest of it. */
@Composable
internal fun MainButtonRoom(style: TextStyle) {
    ChangingWords(MainActions.map { stringResource(face(it).label) }, "", style = style)
    for (wait in listOf(
        R.string.downloads_finding_matches,
        R.string.downloads_importing,
        R.string.downloads_checking_library,
        R.string.downloads_dismiss,
    )) {
        ChangingWords(emptyList(), "", working = stringResource(wait), style = style)
    }
    HideMatches(style, isShown = false)
}

@Composable
private fun HideMatches(style: TextStyle, isShown: Boolean) {
    Row(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
        modifier = if (isShown) Modifier else Modifier.alpha(0f).clearAndSetSemantics {},
    ) {
        Text(stringResource(R.string.downloads_hide_matches), style = style)
        Icon(Icons.Filled.KeyboardArrowUp, contentDescription = null, modifier = Modifier.size(18.dp))
    }
}

@Composable
internal fun MainButton(
    action: FfiTransferAction,
    title: String,
    isKept: Boolean,
    isFinding: Boolean,
    isOpen: Boolean,
    isImporting: Boolean,
    /** As wide as the longest word of all of them, so that those of a wide list start on one line. */
    sharesWidth: Boolean,
    /** What it has where it does not. */
    width: Dp,
    onClick: () -> Unit,
    modifier: Modifier,
    isChecking: Boolean = false,
    isHeld: Boolean = false,
    /** Null where the button never says that it takes the row off the list. */
    isRemoving: Boolean? = null,
    /** How long it cannot be asked for yet. */
    seconds: Long? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val looks = action == FfiTransferAction.CHECK_LIBRARY
    val word = stringResource(face(action).label)
    val checking = stringResource(R.string.downloads_checking_library)
    val finding = stringResource(R.string.downloads_finding_matches)
    val importing = stringResource(R.string.downloads_importing)
    val hide = stringResource(R.string.downloads_hide_matches)
    val removing = stringResource(R.string.downloads_dismiss)
    val later = seconds?.let { stringResource(R.string.downloads_try_again_in, it.toString()) }
    val wait = when {
        isRemoving == true -> removing
        looks -> checking.takeIf { isChecking }
        // What is open can be hidden also while it is imported or loads again.
        isOpen -> null
        isImporting -> importing
        isFinding -> finding
        else -> null
    }
    val isBusy = wait != null || looks && isImporting
    val hides = wait == null && isOpen && !looks
    val label = wait ?: if (hides) hide else later ?: word
    val style = type.body.copy(fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
    val asks = looks ||
        action == FfiTransferAction.CHOOSE_MATCH ||
        action == FfiTransferAction.EDIT_TAGS ||
        action == FfiTransferAction.PICK_SOURCE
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
        onClick = { if (place.press() && !isBusy && !isHeld && seconds == null) onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = if (isGold) colors.gold else colors.surfaceHigh,
            contentColor = when {
                isGold -> colors.sunken
                label == later -> colors.textMuted
                else -> colors.textPrimary
            },
        ),
        border = if (isGold || label == later) null else BorderStroke(1.dp, colors.borderDefault),
        contentPadding = PaddingValues(horizontal = ButtonPadding, vertical = 8.dp),
        // Every row has one, so it says which it is.
        modifier = modifier
            .heldAfterMoves(rememberHold(does = action))
            .heightIn(min = 48.dp)
            .semantics {
                contentDescription = "$label: $title"
                if (isBusy || seconds != null) disabled()
            }
            .heldBack(isHeld),
    ) {
        // Everything it can say lies in one place, so its size never changes.
        Box(contentAlignment = Alignment.Center) {
            if (sharesWidth) MainButtonRoom(style)
            val opens = isKept && !looks
            ChangingWords(listOfNotNull(word, later), if (wait == null && !hides) label else "", style = style)
            val waits = when {
                looks -> listOf(checking)
                opens -> listOf(finding, importing)
                else -> emptyList()
            } + listOfNotNull(removing.takeIf { isRemoving != null })
            // Large letters take the room of what turns beside them.
            val turns = sharesWidth || longestWord(waits, style) + 26.dp <= width - ButtonPadding * 2
            for (each in waits) {
                ChangingWords(
                    words = listOf(each),
                    showing = if (each == wait) each else "",
                    working = each.takeIf { turns },
                    style = style,
                )
            }
            if (opens) HideMatches(style, isShown = hides)
        }
    }
}

/** Nothing for a download that is over without a word on whether the library shows it. */
@Composable
private fun RowProgress(group: FfiTransferGroup, isStopping: Boolean, isListOld: Boolean, onStop: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    if (group.items.any { it.canCancel }) {
        StopButton(
            percent = group.percent.toInt(),
            action = if (group.isAlbum) R.string.downloads_cancel_album else R.string.downloads_cancel_download,
            title = group.title,
            isStopping = isStopping,
            isListOld = isListOld,
            onClick = onStop,
        )
    } else if (group.activeCount > 0u && isListOld) {
        // Nothing turns that nobody has word of.
        Canvas(Modifier.size(RingSize)) { ring(0, colors.surfaceHighest, colors.textMuted) }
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
    /** The ring shows what was known last, and only the cross is held back. */
    isListOld: Boolean,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    IconButton(
        // It keeps its colours, and the focus, while it waits.
        onClick = { if (!isStopping && !isListOld) onClick() },
        modifier = Modifier
            .reachesOver(start = 6.dp, end = 6.dp, vertical = TargetReach)
            .heldAfterMoves(rememberHold())
            .size(48.dp)
            .semantics { if (isStopping || isListOld) disabled() },
    ) {
        Canvas(Modifier.size(RingSize)) {
            ring(percent, colors.surfaceHighest, if (isListOld) colors.textMuted else colors.leafSolid)
        }
        Icon(
            imageVector = Icons.Outlined.Close,
            contentDescription = "${stringResource(action)}: $title",
            tint = colors.textSecondary,
            modifier = Modifier
                .size(14.dp)
                .alpha(if (isListOld) 0.5f else 1f),
        )
    }
}

private class DotsFocus {
    var isHeld by mutableStateOf(false)
}

internal fun DrawScope.ring(percent: Int, track: Color, done: Color, width: Dp = RingStroke) {
    val stroke = Stroke(width = width.toPx(), cap = StrokeCap.Round)
    val edge = Offset(stroke.width / 2, stroke.width / 2)
    val ring = Size(size.width - stroke.width, size.height - stroke.width)
    drawArc(track, 0f, 360f, false, edge, ring, style = stroke)
    if (percent > 0) drawArc(done, -90f, 3.6f * percent, false, edge, ring, style = stroke)
}

@Composable
private fun SongRow(
    item: FfiTransferItem,
    width: Dp,
    margin: Dp,
    isStopping: Boolean,
    isListOld: Boolean,
    /** What waits for a list that is up to date. */
    held: List<FfiTransferAction>,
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
    // The dots are narrow. Their target goes over the words before them, which are not pressed.
    val dotsReach = if (item.canCancel) MenuReach else 22.dp
    val dots = if (item.menu.isEmpty()) 0.dp else dotsWidth(margin, dotsReach)
    val endWidth = endWidth(status, mark)
    val statusFits = endWidth <= width - SongWidth - ring - dots
    val problem = item.problem?.let { stringResource(problemText(it)) }
    val wordsFit = longestWord(listOfNotNull(status.takeIf { !statusFits }, problem, notice?.text)) <=
        width - ring - dots - (if (statusFits) endWidth else mark.width)
    val words: @Composable () -> Unit = {
        val line = type.bodySm.inLinesOf(19.5.sp)
        if (!statusFits) Text(status, style = line, color = mark.toneBelow())
        problem?.let { Text(it, style = line, color = colors.textSecondary) }
        notice?.let { TransferReason(it.text, isOld = true, isQuiet = it.isQuiet, isSaid = saysNotice) }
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
                    isListOld = isListOld,
                    onClick = onStop,
                )
            }
            RowMenu(
                title = item.title,
                menu = item.menu,
                held = held,
                sent = setOfNotNull(
                    FfiTransferAction.TRY_AGAIN.takeIf { item.importSent },
                    FfiTransferAction.CHECK_LIBRARY.takeIf { item.isChecking },
                ),
                margin = margin,
                before = dotsReach,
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

/**
 * What the same line says while the list is old, or again when it is not. It takes its room too, so
 * the row stays as high as it was.
 */
private fun FfiTransferNote.twin(): FfiTransferNote? = when (this) {
    is FfiTransferNote.Downloading -> FfiTransferNote.LastUpdate(percent)
    is FfiTransferNote.LastUpdate -> FfiTransferNote.Downloading(percent)
    else -> null
}

@Composable
private fun noteText(note: FfiTransferNote): String = when (note) {
    is FfiTransferNote.Problem -> stringResource(problemText(note.problem))
    is FfiTransferNote.NeedAttention -> songCount(R.plurals.downloads_need_attention, note.songs)
    is FfiTransferNote.AlreadyIn -> stringResource(R.string.downloads_already_in, note.songs.toInt())
    is FfiTransferNote.ImportedSongs -> songCount(R.plurals.activity_count_imported, note.songs)
    is FfiTransferNote.StillDownloading -> stringResource(R.string.downloads_still_downloading, note.songs.toInt())
    is FfiTransferNote.AddingSongs -> songCount(R.plurals.downloads_adding_count, note.songs)
    is FfiTransferNote.Cancelled -> stringResource(R.string.downloads_batch_cancelled, note.songs.toInt())
    is FfiTransferNote.FailedSongs -> stringResource(R.string.downloads_batch_failed, note.songs.toInt())
    is FfiTransferNote.Downloading -> stringResource(R.string.downloads_downloading_pct, note.percent.toString())
    is FfiTransferNote.LastUpdate -> stringResource(R.string.downloads_last_update, note.percent.toString())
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
    is FfiTransferNote.TriesAgain -> stringResource(R.string.downloads_tries_again, clockTime(note.at))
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

/** Nothing without a menu, once that is closed. */
@Composable
internal fun RowMenu(
    title: String,
    menu: List<FfiTransferAction>,
    /** What waits for a list that is up to date. */
    held: List<FfiTransferAction>,
    /** What the server was asked for already. */
    sent: Set<FfiTransferAction>,
    margin: Dp,
    /** How far the target goes over what stands before it. */
    before: Dp = MenuReach,
    artist: String = "",
    onFocused: (Boolean) -> Unit = {},
    onPick: (FfiTransferAction) -> Unit,
) {
    val open = remember { mutableStateOf(false) }
    if (menu.isEmpty() && !open.value) return
    RowDots(title, margin, before, subtitle = artist.ifBlank { null }, open = open, onFocused = onFocused) {
        val opened = remember { menu }
        openMenu(opened, menu).forEach { (action, isOffered) ->
            val face = face(action)
            val deletes = action == FfiTransferAction.DISCARD
            if (deletes && opened.size > 1) MenuDivider()
            MenuEntry(
                icon = face.icon,
                label = stringResource(face.label),
                hint = face.hint?.let { stringResource(it) },
                tone = if (deletes) MenuTone.DANGER else MenuTone.PLAIN,
                enabled = isOffered && action !in sent && action !in held,
                onClick = { onPick(action) },
            )
        }
    }
}

/** The dots, not their target, end where the text of other rows does. The target stays inside the card. */
@Composable
internal fun RowDots(
    title: String,
    margin: Dp,
    before: Dp = MenuReach,
    subtitle: String? = null,
    open: MutableState<Boolean> = remember { mutableStateOf(false) },
    onFocused: (Boolean) -> Unit = {},
    entries: @Composable ColumnScope.() -> Unit,
) {
    val hold = rememberHold()
    DotsMenu(
        label = stringResource(R.string.android_common_more_options_item_cd, title),
        title = title,
        subtitle = subtitle,
        dotsToEnd = margin,
        open = open,
        dots = Modifier.heldAfterMoves(hold).onFocusChanged { onFocused(it.isFocused) },
        entries = Modifier.passedOver(hold),
        modifier = Modifier.reachesOver(start = before, end = margin, vertical = TargetReach),
        content = entries,
    )
}

private val MenuReach = 12.dp

/** What the dots take from their row, with the gap of 12 dp before them. */
private fun dotsWidth(margin: Dp, before: Dp = MenuReach): Dp = 60.dp - before - margin
