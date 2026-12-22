package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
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
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlin.math.roundToInt
import org.soulbeet.app.MatchPickerUiState
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.core.FfiImportChoice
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

/** What the list asks for. */
internal class TransferListActions(
    val stop: (items: List<FfiTransferItem>) -> Unit,
    val clearHistory: () -> Unit,
    val remove: (items: List<String>) -> Unit,
    val reviewDiscard: (item: String, title: String) -> Unit,
    val findMatches: (item: String) -> Unit,
    val closeMatches: () -> Unit,
    val import: (item: String, choice: FfiImportChoice) -> Unit,
    val showDetails: (groupId: String) -> Unit,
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
    // Kept here, as a row is built anew when it changes its card or its section.
    var openAlbums by remember { mutableStateOf(emptySet<String>()) }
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
                    shareCards(rows) { it.value.main == null }.forEach { card ->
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
                                                songsOpen = group.groupId in openAlbums,
                                                onSongsOpen = { open ->
                                                    val id = group.groupId
                                                    openAlbums = if (open) openAlbums + id else openAlbums - id
                                                },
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
        FfiTransferSection.NEEDS_SOURCE -> R.string.downloads_needs_source to R.string.downloads_needs_source_hint
        FfiTransferSection.NEEDS_MATCH -> R.string.downloads_state_needs_match to R.string.downloads_needs_match_hint
        FfiTransferSection.FAILED -> R.string.downloads_state_failed to null
        FfiTransferSection.IN_PROGRESS -> R.string.downloads_state_in_progress to null
        FfiTransferSection.COMPLETED -> R.string.downloads_state_completed to R.string.downloads_clear_history_hint
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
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
                modifier = Modifier
                    .weight(1f)
                    .semantics { heading() },
            )
            if (section == FfiTransferSection.COMPLETED) {
                TextButton(
                    onClick = onClearHistory,
                    contentPadding = PaddingValues(horizontal = 8.dp),
                    modifier = Modifier
                        .reachesOver(start = 8.dp, end = 8.dp, vertical = 12.dp)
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
    matchPicker: MatchPickerUiState?,
    listWidth: Dp,
    songsOpen: Boolean,
    onSongsOpen: (Boolean) -> Unit,
    actions: TransferListActions,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isWide = listWidth >= WideList
    // What is seen ends as far from the right edge of the card as it starts from the left one.
    val margin = if (isWide) 16.dp else 14.dp
    val rowWidth = listWidth - margin * 2
    // While its matches load or show, the button is about them.
    val main = group.main?.let {
        if (matchPicker?.loading == true || matchPicker?.choices != null) FfiTransferAction.CHOOSE_MATCH else it
    }
    val button: (@Composable (Modifier) -> Unit)? = main?.let { action ->
        { width ->
            MainButton(
                action = action,
                picker = matchPicker,
                onClick = {
                    if (matchPicker?.choices != null) actions.closeMatches() else actions.start(action, group)
                },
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
                        .then(
                            when {
                                group.isAlbum -> Modifier.opensSongs(songsOpen, onSongsOpen)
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
                        rowLine(group)?.let { Text(text = it, style = type.bodySm, color = colors.textPrimary) }
                    }
                }
                if (isWide) button?.invoke(Modifier.widthIn(min = 168.dp))
                RowEnd(group, rowWidth, actions.stop)
                RowMenu(group.title, group.menu.filter { it != main }, margin) { actions.start(it, group) }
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
            Column(Modifier.padding(horizontal = margin, vertical = 4.dp)) {
                group.items.forEach { item ->
                    SongRow(item, rowWidth, onStop = { actions.stop(listOf(item)) })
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
    action: FfiTransferAction,
    picker: MatchPickerUiState?,
    onClick: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isOpen = picker?.choices != null
    val isBusy = picker?.isBusy == true
    val asks = action == FfiTransferAction.CHOOSE_MATCH || action == FfiTransferAction.PICK_SOURCE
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
                    else -> face(action).label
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
        FfiTransferSection.NEEDS_SOURCE, FfiTransferSection.NEEDS_MATCH, FfiTransferSection.FAILED -> {}
        FfiTransferSection.IN_PROGRESS -> {
            val stoppable = group.items.filter { it.canCancel }
            if (stoppable.isEmpty()) {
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

private val RingSize = 36.dp
private val RingStroke = 2.5.dp

/** How much is downloaded, around the cross that stops it. The target reaches over the ring. */
@Composable
private fun StopButton(percent: Int, label: String, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    IconButton(
        onClick = onClick,
        modifier = Modifier
            .reachesOver(start = 6.dp, end = 6.dp, vertical = TargetReach)
            .size(48.dp),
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

/** How it goes, and what still downloads behind a song that waits. */
@Composable
private fun rowLine(group: FfiTransferGroup): String? = listOfNotNull(
    group.note?.let { noteText(it) },
    group.stillDownloading.toInt().takeIf { it > 0 }?.let { stringResource(R.string.downloads_still_downloading, it) },
).joinToString(" · ").ifEmpty { null }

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
}

/** The dots, not their target, end where the text of other rows does. The target stays inside the card. */
@Composable
private fun RowMenu(title: String, menu: List<FfiTransferAction>, margin: Dp, onPick: (FfiTransferAction) -> Unit) {
    if (menu.isEmpty()) return
    val colors = LocalSoulbeetColors.current
    val touches = remember { MutableInteractionSource() }
    var expanded by remember { mutableStateOf(false) }
    Box(Modifier.reachesOver(start = 12.dp, end = margin, vertical = TargetReach)) {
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
                            RowMenuItem(action) {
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
private fun RowMenuItem(action: FfiTransferAction, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val face = face(action)
    val deletes = action == FfiTransferAction.DISCARD
    Row(
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .clickable(role = Role.Button, onClick = onClick)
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
