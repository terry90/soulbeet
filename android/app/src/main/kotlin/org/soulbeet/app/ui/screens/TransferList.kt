package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.MusicNote
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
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
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt
import org.soulbeet.app.MatchPickerUiState
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.core.FfiImportChoice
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

/** What the list asks for. */
internal class TransferListActions(
    val stop: (items: List<FfiTransferItem>) -> Unit,
    val clearHistory: () -> Unit,
    val remove: (items: List<String>) -> Unit,
    val reviewDiscard: (item: String, title: String) -> Unit,
    val findMatches: (item: String) -> Unit,
    val closeMatches: () -> Unit,
    val import: (item: String, choice: FfiImportChoice) -> Unit,
)

/** What needs its listener, then what is moving, then what is over. The groups come in this order. */
@Composable
internal fun TransferList(
    groups: List<FfiTransferGroup>,
    matchPicker: MatchPickerUiState?,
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
                    SectionHeading(section, listWidth, actions.clearHistory)
                    // Rows with a button stand by themselves, the others share a card.
                    shareCards(rows) { it.value.mainAction() == null }.forEach { card ->
                        key(card.first().value.groupId) {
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
                                                    focus.requestFocus()
                                                    onFocused()
                                                }
                                            }
                                            TransferRow(
                                                group = group,
                                                matchPicker = matchPicker?.takeIf { it.itemKey == group.keptItem },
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

@Composable
private fun SectionHeading(section: FfiTransferSection, listWidth: Dp, onClearHistory: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val (title, hint) = when (section) {
        FfiTransferSection.NEEDS_MATCH -> R.string.downloads_state_needs_match to R.string.downloads_needs_match_hint
        FfiTransferSection.FAILED -> R.string.downloads_state_failed to null
        FfiTransferSection.IN_PROGRESS -> R.string.downloads_state_in_progress to null
        FfiTransferSection.COMPLETED -> R.string.downloads_state_completed to R.string.downloads_clear_history_hint
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            val icon: Pair<ImageVector, Color>? = when (section) {
                FfiTransferSection.NEEDS_MATCH -> Icons.Outlined.WarningAmber to colors.gold
                FfiTransferSection.FAILED -> Icons.Outlined.ErrorOutline to colors.crimsonText
                else -> null
            }
            icon?.let { (image, tint) ->
                Icon(imageVector = image, contentDescription = null, tint = tint, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
            }
            Text(
                text = stringResource(title),
                style = type.titleMd,
                color = colors.textPrimary,
                modifier = Modifier
                    .weight(1f)
                    .semantics { heading() },
            )
            if (section == FfiTransferSection.COMPLETED) {
                TextButton(
                    onClick = onClearHistory,
                    contentPadding = PaddingValues(horizontal = 8.dp),
                    modifier = Modifier
                        .reachesOver(horizontal = 8.dp, vertical = 12.dp)
                        .widthIn(max = listWidth / 2)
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
private fun Modifier.reachesOver(horizontal: Dp = 0.dp, vertical: Dp = 0.dp) = layout { measurable, constraints ->
    val (x, y) = horizontal.roundToPx() to vertical.roundToPx()
    val placeable = measurable.measure(constraints.offset(2 * x, 2 * y))
    layout(placeable.width - 2 * x, placeable.height - 2 * y) { placeable.place(-x, -y) }
}

private enum class MainAction(@StringRes val label: Int) {
    CHOOSE_MATCH(R.string.downloads_choose_match),
    REMOVE(R.string.downloads_dismiss),
}

private fun FfiTransferGroup.needsAttention() =
    section == FfiTransferSection.NEEDS_MATCH || section == FfiTransferSection.FAILED

private fun FfiTransferGroup.mainAction(): MainAction? = when {
    !needsAttention() -> null
    canImport -> MainAction.CHOOSE_MATCH
    removable.isNotEmpty() -> MainAction.REMOVE
    else -> null
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TransferRow(
    group: FfiTransferGroup,
    matchPicker: MatchPickerUiState?,
    listWidth: Dp,
    actions: TransferListActions,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isWide = listWidth >= WideList
    var songsOpen by remember { mutableStateOf(false) }
    val startPadding = if (isWide) 16.dp else 14.dp
    val rowWidth = listWidth - startPadding - 14.dp
    val button: (@Composable (Modifier) -> Unit)? = group.mainAction()?.let { action ->
        { width ->
            MainButton(
                action = action,
                picker = matchPicker,
                onClick = {
                    when {
                        action == MainAction.REMOVE -> actions.remove(group.removable)
                        matchPicker?.choices != null -> actions.closeMatches()
                        else -> group.keptItem?.let(actions.findMatches)
                    }
                },
                modifier = width,
            )
        }
    }

    Column(modifier.fillMaxWidth()) {
        Column(Modifier.padding(start = startPadding, end = 14.dp, top = 14.dp, bottom = 14.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier
                        .weight(1f)
                        .then(if (group.isAlbum) Modifier.opensSongs(songsOpen) { songsOpen = it } else Modifier),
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
                            style = type.body.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                        )
                        if (group.isAlbum) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                if (group.artist.isNotBlank()) {
                                    Text("${group.artist} ·", style = type.bodySm, color = colors.textSecondary)
                                }
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text(
                                        text = pluralStringResource(
                                            R.plurals.android_plural_tracks,
                                            group.items.size,
                                            group.items.size,
                                        ),
                                        style = type.bodySm,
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
                        } else if (group.artist.isNotBlank()) {
                            Text(text = group.artist, style = type.bodySm, color = colors.textSecondary)
                        }
                        group.note?.let { Text(text = noteText(it), style = type.bodySm, color = colors.textPrimary) }
                    }
                }
                if (isWide) button?.invoke(Modifier.widthIn(min = 168.dp))
                RowEnd(group, rowWidth, actions.stop)
                RowMenu(group, actions)
            }
            if (!isWide && button != null) {
                Spacer(Modifier.size(14.dp))
                button(Modifier.fillMaxWidth())
            }
            matchPicker?.error?.let {
                Text(
                    text = it,
                    style = type.bodySm,
                    color = colors.crimsonText,
                    modifier = Modifier
                        .padding(top = 10.dp)
                        .semantics { liveRegion = LiveRegionMode.Polite },
                )
            }
        }
        matchPicker?.choices?.let {
            HorizontalDivider(color = colors.borderSubtle)
            MatchPickerSection(
                choices = it,
                busy = matchPicker.submitting,
                onChoose = { choice -> actions.import(matchPicker.itemKey, choice) },
            )
        }
        if (songsOpen && group.isAlbum) {
            HorizontalDivider(color = colors.borderSubtle)
            Column(Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) {
                group.items.forEach { item ->
                    SongRow(item, listWidth - 32.dp, onStop = { actions.stop(listOf(item)) })
                }
            }
        }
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
    action: MainAction,
    picker: MatchPickerUiState?,
    onClick: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isOpen = action == MainAction.CHOOSE_MATCH && picker?.choices != null
    val isBusy = picker?.isBusy == true
    val isGold = action == MainAction.CHOOSE_MATCH && !isOpen
    Button(
        // It keeps its colours, and the focus, while it waits.
        onClick = { if (!isBusy) onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = if (isGold) colors.gold else colors.surfaceHigh,
            contentColor = if (isGold) colors.sunken else colors.textPrimary,
        ),
        border = if (isGold) null else BorderStroke(1.dp, colors.borderDefault),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 8.dp),
        modifier = modifier.heightIn(min = 48.dp),
    ) {
        if (isBusy) {
            CircularProgressIndicator(
                color = if (isGold) colors.sunken else colors.textPrimary,
                strokeWidth = 2.dp,
                modifier = Modifier.size(16.dp),
            )
            Spacer(Modifier.width(8.dp))
        }
        Text(
            text = stringResource(
                when {
                    isOpen -> R.string.downloads_hide_matches
                    picker?.loading == true -> R.string.downloads_finding_matches
                    else -> action.label
                },
            ),
            style = type.body.copy(fontWeight = FontWeight.SemiBold),
        )
        if (isOpen && !isBusy) {
            Spacer(Modifier.width(8.dp))
            Icon(Icons.Filled.KeyboardArrowUp, contentDescription = null, modifier = Modifier.size(18.dp))
        }
    }
}

@Composable
private fun RowEnd(group: FfiTransferGroup, rowWidth: Dp, onStop: (List<FfiTransferItem>) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    when (group.section) {
        FfiTransferSection.NEEDS_MATCH, FfiTransferSection.FAILED -> {}
        FfiTransferSection.IN_PROGRESS -> {
            val stoppable = group.items.filter { it.canCancel }
            if (stoppable.isEmpty()) {
                Box(contentAlignment = Alignment.Center, modifier = Modifier.size(36.dp, 48.dp)) {
                    CircularProgressIndicator(
                        color = colors.accentText,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(20.dp),
                    )
                }
            } else {
                StopButton(
                    percent = group.percent.toInt(),
                    label = stringResource(
                        if (group.isAlbum) R.string.downloads_cancel_album else R.string.downloads_cancel_download,
                    ),
                    onClick = { onStop(stoppable) },
                )
            }
        }
        FfiTransferSection.COMPLETED ->
            if (group.items.all { it.state == FfiTransferState.CANCELLED }) {
                Text(
                    text = stringResource(R.string.downloads_state_cancelled),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            } else {
                InLibrary(room = rowWidth - LeadWidth - 12.dp)
            }
    }
}

/** Only the check stays where the words do not fit into [room]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun InLibrary(room: Dp) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    val label = stringResource(R.string.downloads_state_in_library)
    val words = rememberTextMeasurer().measure(label, style, softWrap = false).size.width
    if (with(LocalDensity.current) { words.toDp() } + 22.dp <= room) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Outlined.Check, contentDescription = null, tint = colors.leafText, modifier = Modifier.size(16.dp))
            Spacer(Modifier.width(6.dp))
            Text(text = label, style = style, color = colors.leafText, softWrap = false)
        }
    } else {
        TooltipBox(
            positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
            tooltip = { PlainTooltip { Text(label) } },
            state = rememberTooltipState(),
        ) {
            Icon(Icons.Outlined.Check, contentDescription = label, tint = colors.leafText, modifier = Modifier.size(16.dp))
        }
    }
}

/** How much is downloaded, around the cross that stops it. */
@Composable
private fun StopButton(percent: Int, label: String, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    IconButton(
        onClick = onClick,
        modifier = Modifier
            .reachesOver(horizontal = 6.dp)
            .size(48.dp),
    ) {
        Canvas(Modifier.size(35.dp)) {
            val stroke = Stroke(width = 2.5.dp.toPx(), cap = StrokeCap.Round)
            val edge = stroke.width / 2
            val ring = Size(size.width - stroke.width, size.height - stroke.width)
            drawArc(colors.surfaceHighest, 0f, 360f, false, Offset(edge, edge), ring, style = stroke)
            if (percent > 0) {
                drawArc(colors.leafSolid, -90f, 3.6f * percent, false, Offset(edge, edge), ring, style = stroke)
            }
        }
        Icon(
            imageVector = Icons.Outlined.Close,
            contentDescription = label,
            tint = colors.textSecondary,
            modifier = Modifier.size(14.dp),
        )
    }
}

@Composable
private fun SongRow(item: FfiTransferItem, width: Dp, onStop: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp),
    ) {
        Text(
            text = item.title,
            style = type.body.copy(fontWeight = FontWeight.Normal, fontSize = 14.sp),
            color = colors.textPrimary,
            modifier = Modifier.weight(1f),
        )
        if (item.state == FfiTransferState.IN_LIBRARY) {
            InLibrary(room = width - SongWidth - 12.dp)
        } else {
            Text(
                text = songStatus(item),
                style = type.bodySm,
                color = colors.textSecondary,
                modifier = Modifier.widthIn(max = width / 2),
            )
        }
        if (item.canCancel) {
            StopButton(
                percent = item.percent(),
                label = "${stringResource(R.string.downloads_cancel_download)}: ${item.title}",
                onClick = onStop,
            )
        }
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
    is FfiTransferNote.AlreadyIn -> stringResource(R.string.downloads_already_in, note.songs.toInt())
    is FfiTransferNote.Problem -> stringResource(problemText(note.problem))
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
    is FfiTransferNote.Cancelled -> stringResource(R.string.downloads_batch_cancelled, note.songs.toInt())
}

@StringRes
private fun problemText(problem: FfiTransferProblem): Int = when (problem) {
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
}

@Composable
private fun RowMenu(group: FfiTransferGroup, actions: TransferListActions) {
    val kept = group.keptItem?.takeIf { group.needsAttention() } ?: return
    val colors = LocalSoulbeetColors.current
    var expanded by remember { mutableStateOf(false) }
    Box(Modifier.reachesOver(horizontal = 6.dp)) {
        IconButton(
            onClick = { expanded = true },
            modifier = Modifier
                .size(48.dp)
                .background(if (expanded) colors.surfaceHighest else Color.Transparent, SoulbeetShapes.full),
        ) {
            Icon(
                imageVector = Icons.Filled.MoreVert,
                contentDescription = stringResource(R.string.android_common_more_options_item_cd, group.title),
                tint = if (expanded) colors.textPrimary else colors.textSecondary,
                modifier = Modifier.size(20.dp),
            )
        }
        DropdownMenu(
            expanded = expanded,
            onDismissRequest = { expanded = false },
            shape = SoulbeetShapes.md,
            containerColor = colors.surfaceHigh,
            modifier = Modifier.width(280.dp),
        ) {
            if (group.canImport) {
                RowMenuItem(
                    icon = Icons.AutoMirrored.Outlined.DriveFileMove,
                    label = R.string.downloads_current_tags,
                    hint = R.string.downloads_current_tags_hint,
                    color = colors.textPrimary,
                    iconColor = colors.textSecondary,
                    onClick = {
                        expanded = false
                        actions.import(kept, FfiImportChoice.AsIs)
                    },
                )
                HorizontalDivider(color = colors.borderDefault, modifier = Modifier.padding(vertical = 6.dp))
            }
            RowMenuItem(
                icon = Icons.Outlined.DeleteOutline,
                label = R.string.downloads_discard_files,
                hint = R.string.downloads_discard_files_hint,
                color = colors.crimsonText,
                iconColor = colors.crimsonText,
                onClick = {
                    expanded = false
                    actions.reviewDiscard(kept, group.title)
                },
            )
        }
    }
}

@Composable
private fun RowMenuItem(
    icon: ImageVector,
    @StringRes label: Int,
    @StringRes hint: Int,
    color: Color,
    iconColor: Color,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    DropdownMenuItem(
        text = {
            Column {
                Text(stringResource(label), style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp), color = color)
                Text(
                    text = stringResource(hint),
                    style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 17.sp),
                    color = colors.textSecondary,
                )
            }
        },
        leadingIcon = {
            Icon(imageVector = icon, contentDescription = null, tint = iconColor, modifier = Modifier.size(20.dp))
        },
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 10.dp),
        onClick = onClick,
    )
}
