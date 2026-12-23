package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.selection.triStateToggleable
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiPickAll
import org.soulbeet.core.FfiPickCard
import org.soulbeet.core.FfiPickSong
import org.soulbeet.core.FfiPickSongState
import org.soulbeet.core.SourcePickHandleInterface

/** The tile and the tick boxes below it. */
private val LeadColumn = 44.dp
private val ColumnGap = 12.dp

/** With the line around the card. */
private val CardSide = 15.dp

/** What the state at the end of a row leaves to the name of its song. */
private val SongName = 96.dp

/** One source and its songs. */
@Composable
internal fun SourceCard(
    card: FfiPickCard,
    pick: SourcePickHandleInterface,
    sending: Boolean,
    /** The key of the song that gets the focus back. */
    returnTo: String?,
    onReturned: () -> Unit,
    onDetails: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    CardFrame {
        SourceHead(
            card = card,
            isOpen = card.open,
            modifier = Modifier
                .clip(SoulbeetShapes.md)
                .clickable(role = Role.Button) { pick.toggleCard(card.key) }
                .semantics {
                    if (card.open) {
                        collapse { pick.toggleCard(card.key); true }
                    } else {
                        expand { pick.toggleCard(card.key); true }
                    }
                },
        )
        if (card.open) {
            val name = "${card.title} · ${card.service}"
            BoxWithConstraints(
                Modifier
                    .padding(horizontal = CardSide)
                    .padding(bottom = 4.dp)
                    .semantics {
                        contentDescription = name
                        isTraversalGroup = true
                    },
            ) {
                val fontScale = LocalDensity.current.fontScale
                val stateWidth = (maxWidth - LeadColumn - SongName - ColumnGap * 2).coerceAtMost(132.dp * fontScale)
                // Enlarged words that would break stand below the names instead.
                val isBelow = fontScale > 1f && card.songs.any { song ->
                    songAnswer(song.state)?.let { measured(stringResource(it), StateText) > stateWidth } == true
                }
                Column {
                    HorizontalDivider(color = colors.borderSubtle)
                    SelectAll(card, sending, onToggle = { pick.toggleAll(card.key) }, onDetails)
                    HorizontalDivider(color = colors.borderSubtle)
                    for (song in card.songs) {
                        Song(song, sending, stateWidth, isBelow, song.key == returnTo, onReturned) { pick.toggleSong(song.key) }
                    }
                }
            }
        }
    }
}

/** A source of an earlier search. Nothing can be taken from it now. */
@Composable
internal fun EarlierCard(card: FfiPickCard, modifier: Modifier = Modifier) {
    CardFrame(modifier.alpha(0.5f)) { SourceHead(card, isOpen = null) }
}

@Composable
private fun CardFrame(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    val colors = LocalSoulbeetColors.current
    Surface(
        shape = SoulbeetShapes.md,
        color = colors.surface,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier.fillMaxWidth(),
    ) {
        Column(content = content)
    }
}

@Composable
private fun SourceHead(card: FfiPickCard, isOpen: Boolean?, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(ColumnGap),
        modifier = modifier
            .fillMaxWidth()
            .padding(CardSide),
    ) {
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier
                .size(LeadColumn)
                .background(colors.surfaceHigh, SoulbeetShapes.sm),
        ) {
            Icon(Icons.Outlined.Album, contentDescription = null, tint = colors.textSecondary, modifier = Modifier.size(22.dp))
        }
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
            // The label may still come, and nothing below may move then.
            if (!card.best) SourceWords(card, isBest = true, Modifier.alpha(0f).clearAndSetSemantics {})
            SourceWords(card, isBest = card.best)
        }
        if (isOpen != null) {
            Icon(
                imageVector = if (isOpen) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
                contentDescription = null,
                tint = colors.textSecondary,
                modifier = Modifier
                    .hangs(end = 5.dp)
                    .size(20.dp),
            )
        }
    }
}

/** What a source says of itself. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SourceWords(card: FfiPickCard, isBest: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val line = pickText(13, 19.5f)
    val best = stringResource(R.string.search_best_match)
    val label = pickText(11, 20f, FontWeight.SemiBold)
    val measured = rememberTextMeasurer().measure(best, label, softWrap = false).size.width
    // It stands behind the last word, as a word does.
    val badge = with(LocalDensity.current) {
        Placeholder((measured.toDp() + 17.dp).toSp(), 20.sp, PlaceholderVerticalAlign.Center)
    }
    Column(modifier) {
        Text(
            text = buildAnnotatedString {
                append(card.title)
                if (isBest) {
                    append("  ")
                    appendInlineContent("best", best)
                }
            },
            inlineContent = mapOf(
                "best" to InlineTextContent(badge) {
                    Text(
                        text = best,
                        style = label,
                        color = colors.accentText,
                        softWrap = false,
                        modifier = Modifier
                            .background(colors.accentSurface, SoulbeetShapes.full)
                            .padding(horizontal = 8.dp)
                            .clearAndSetSemantics {},
                    )
                },
            ),
            style = pickText(15, 20.25f, FontWeight.SemiBold),
            color = colors.textPrimary,
        )
        Text(
            text = listOfNotNull(card.artist, card.service.ifEmpty { null }).joinToString(" · "),
            style = line,
            color = colors.textSecondary,
        )
        val facts = sourceFacts(card)
        // A number never leaves its unit.
        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            facts.forEachIndexed { nth, fact ->
                val said = if (nth < facts.lastIndex) "$fact ·" else fact
                Text(said, style = line, color = colors.textPrimary, softWrap = false)
            }
        }
        card.credit?.let { Text(it, style = pickText(12, 18f), color = colors.textMuted) }
    }
}

/** The row above the songs. The way to the details goes below when enlarged words would break beside it. */
@Composable
private fun SelectAll(card: FfiPickCard, sending: Boolean, onToggle: () -> Unit, onDetails: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val all = when (card.all) {
        FfiPickAll.NO_BOX -> null
        FfiPickAll.NONE -> ToggleableState.Off
        FfiPickAll.SOME -> ToggleableState.Indeterminate
        FfiPickAll.ALL -> ToggleableState.On
    }
    val content = @Composable {
        SongColumns(
            modifier = Modifier
                .heightIn(min = 48.dp)
                .then(
                    if (all == null) Modifier else Modifier.triStateToggleable(
                        state = all,
                        enabled = !sending,
                        role = Role.Checkbox,
                        onClick = onToggle,
                    ),
                ),
            lead = { if (all != null) TickBox(all, sending) },
        ) {
            Text(
                text = if (all != null) stringResource(R.string.modal_select_all) else trackCount(card.tracks),
                style = pickText(13, 19f),
                color = colors.textSecondary,
                modifier = Modifier.weight(1f),
            )
        }
        WordButton(
            word = stringResource(R.string.downloads_diag_details),
            name = stringResource(R.string.downloads_details_for, card.title),
            onClick = onDetails,
        )
    }
    Layout(content) { (songs, details), constraints ->
        val width = constraints.maxWidth
        val detailsRoom = details.maxIntrinsicWidth(Constraints.Infinity) + ColumnGap.roundToPx()
        val isBeside = songs.maxIntrinsicWidth(Constraints.Infinity) + detailsRoom <= width
        val row = songs.measure(Constraints.fixedWidth(if (isBeside) width - detailsRoom else width))
        val word = details.measure(Constraints(maxWidth = width))
        val height = if (isBeside) maxOf(row.height, word.height) else row.height + word.height
        layout(width, height) {
            row.placeRelative(0, if (isBeside) (height - row.height) / 2 else 0)
            word.placeRelative(width - word.width, if (isBeside) (height - word.height) / 2 else row.height)
        }
    }
}

@Composable
private fun Song(
    song: FfiPickSong,
    sending: Boolean,
    stateWidth: Dp,
    /** Whether the state has a line of its own. */
    isBelow: Boolean,
    isReturn: Boolean,
    onReturned: () -> Unit,
    onToggle: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val answer = songAnswer(song.state)
    val isTicked = song.state == FfiPickSongState.TICKED
    val focus = remember { FocusRequester() }
    if (isReturn) {
        LaunchedEffect(Unit) {
            focus.requestFocusIfPresent()
            onReturned()
        }
    }
    SongColumns(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .focusRequester(focus)
            .then(
                if (answer != null) {
                    Modifier
                        .focusable()
                        .semantics(mergeDescendants = true) {}
                } else {
                    Modifier.toggleable(isTicked, enabled = !sending, role = Role.Checkbox, onValueChange = { onToggle() })
                },
            ),
        lead = { if (answer == null) TickBox(if (isTicked) ToggleableState.On else ToggleableState.Off, sending) },
    ) {
        val name = @Composable { modifier: Modifier ->
            Text(song.title, modifier, colors.textPrimary, style = pickText(14, 19f))
        }
        val state = @Composable { modifier: Modifier, align: TextAlign ->
            answer?.let {
                val isFine = song.state == FfiPickSongState.QUEUED || song.state == FfiPickSongState.ALREADY_DOWNLOADING
                val color = if (isFine) colors.textSecondary else colors.gold
                Text(stringResource(it), modifier, color, style = StateText, textAlign = align)
            }
        }
        if (isBelow) {
            Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
                name(Modifier)
                state(Modifier, TextAlign.Start)
            }
        } else {
            name(Modifier.weight(1f).padding(vertical = 6.dp))
            state(Modifier.widthIn(max = stateWidth), TextAlign.End)
        }
    }
}

private val StateText @Composable get() = pickText(13, 18f)

@Composable
private fun SongColumns(
    modifier: Modifier,
    lead: @Composable () -> Unit,
    content: @Composable RowScope.() -> Unit,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(ColumnGap),
        modifier = modifier,
    ) {
        Box(Modifier.width(LeadColumn), contentAlignment = Alignment.Center) { lead() }
        content()
    }
}

@Composable
internal fun TickBox(state: ToggleableState, isLocked: Boolean) {
    val colors = LocalSoulbeetColors.current
    val shape = SoulbeetShapes.xs
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .alpha(if (isLocked) 0.45f else 1f)
            .size(20.dp)
            .then(
                if (state == ToggleableState.Off) {
                    Modifier.border(1.5.dp, colors.textMuted, shape)
                } else {
                    Modifier.background(colors.leafSolid, shape)
                },
            ),
    ) {
        when (state) {
            ToggleableState.Off -> {}
            ToggleableState.On -> Icon(Icons.Filled.Check, null, Modifier.size(16.dp), tint = colors.leafInk)
            ToggleableState.Indeterminate -> Icon(Icons.Filled.Remove, null, Modifier.size(16.dp), tint = colors.leafInk)
        }
    }
}

/** The technical side of a source, which its card leaves out. */
@Composable
internal fun SourceDetailsDialog(card: FfiPickCard, onClose: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val shade = colors.sunken.copy(alpha = 0.4f)
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(
            shape = SoulbeetShapes.lg,
            color = colors.surfaceLow,
            border = BorderStroke(1.dp, colors.borderSubtle),
            modifier = Modifier
                .padding(16.dp)
                .widthIn(max = 512.dp),
        ) {
            Column {
                Text(
                    text = stringResource(R.string.downloads_details_for, card.title),
                    style = pickText(16, 22f, FontWeight.SemiBold),
                    color = colors.textPrimary,
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(shade)
                        .padding(horizontal = 20.dp, vertical = 16.dp)
                        .semantics { heading() },
                )
                HorizontalDivider(color = colors.borderSubtle)
                Column(
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                    modifier = Modifier
                        .weight(1f, fill = false)
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 20.dp, vertical = 18.dp),
                ) {
                    Facts(detailLines(card))
                    if (card.songs.isNotEmpty()) Files(card.songs)
                    card.page?.let { SourcePage(it) }
                }
                HorizontalDivider(color = colors.borderSubtle)
                OutlinedButton(
                    onClick = onClose,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(shade)
                        .padding(horizontal = 20.dp, vertical = 12.dp)
                        .heightIn(min = 48.dp),
                ) {
                    Text(
                        text = stringResource(R.string.modal_close),
                        style = pickText(15, 20f, FontWeight.SemiBold),
                        color = colors.textPrimary,
                    )
                }
            }
        }
    }
}

@Composable
private fun detailLines(card: FfiPickCard): List<Pair<String, String>> {
    val queue = card.queue
    val place = when {
        card.freeSlot == true -> stringResource(R.string.search_free_slot)
        queue != null && queue > 0uL -> stringResource(R.string.search_queue_pos, queue.toString())
        else -> null
    }
    return listOf(
        R.string.downloads_label_service to card.service,
        R.string.downloads_label_source to listOfNotNull(card.owner, place).joinToString(" · "),
        R.string.downloads_label_size to listOfNotNull(sizeText(card.bytes), coverage(card)).joinToString(" · "),
        R.string.downloads_label_speed to speedText(card).orEmpty(),
    ).filter { (_, value) -> value.isNotEmpty() }.map { (label, value) -> stringResource(label) to value }
}

@Composable
private fun Facts(lines: List<Pair<String, String>>) {
    val colors = LocalSoulbeetColors.current
    val style = pickText(13, 19f)
    val measurer = rememberTextMeasurer()
    val widest = lines.maxOf { (label, _) -> measurer.measure(label, style, softWrap = false).size.width }
    val labels = with(LocalDensity.current) { widest.toDp() } + 1.dp
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for ((label, value) in lines) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(16.dp),
                modifier = Modifier.semantics(mergeDescendants = true) {},
            ) {
                Text(label, Modifier.width(labels), colors.textSecondary, style = style)
                Text(value, Modifier.weight(1f), colors.textPrimary, style = pickText(13, 19f, FontWeight.Medium))
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Files(songs: List<FfiPickSong>) {
    val colors = LocalSoulbeetColors.current
    val style = pickText(13, 19f)
    CardFrame {
        songs.forEachIndexed { nth, song ->
            if (nth > 0) HorizontalDivider(color = colors.borderSubtle)
            FlowRow(
                horizontalArrangement = Arrangement.SpaceBetween,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 14.dp, vertical = 10.dp)
                    .semantics(mergeDescendants = true) {},
            ) {
                Text(song.file ?: song.title, Modifier.padding(end = 12.dp), colors.textPrimary, style = style)
                val length = song.seconds?.takeIf { it > 0u }?.let { FormattingUtils.formatDurationSecs(it.toLong()) }
                val about = listOfNotNull(length, sizeText(song.bytes)).joinToString(" · ")
                if (about.isNotEmpty()) Text(about, style = style, color = colors.textSecondary)
            }
        }
    }
}

@Composable
private fun SourcePage(url: String) {
    val links = LocalUriHandler.current
    Box(
        contentAlignment = Alignment.CenterStart,
        modifier = Modifier
            .clip(SoulbeetShapes.sm)
            // The device may have no browser.
            .clickable(role = Role.Button) { runCatching { links.openUri(url) } }
            .heightIn(min = 48.dp),
    ) {
        Text(
            text = stringResource(R.string.search_source_page),
            style = pickText(13, 19f, FontWeight.Medium),
            color = LocalSoulbeetColors.current.accentText,
        )
    }
}
