package org.soulbeet.app.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.UiNotice
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.core.FfiPickLeftOut
import org.soulbeet.core.FfiPickSort
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.SourcePickHandleInterface

/** From the page to the edges of the sheet. */
internal val PageSide = 20.dp

/** What stays in sight of the page below the sheet, whose height never changes. */
private val AboveSheet = 56.dp

/** The sources a search found, the songs to take from them, and one bar that sends them. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun DownloadOptionsSheet(
    shown: SourcePickUi,
    /** Whether Transfers hears from the server. */
    isLive: Boolean,
    onViewTransfers: () -> Unit,
    onDismiss: () -> Unit,
    notice: UiNotice? = null,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        key(shown.of.key) {
            // Lost, and not only on its way, once it was there.
            var wasLive by remember { mutableStateOf(isLive) }
            LaunchedEffect(isLive) { if (isLive) wasLive = true }
            Page(shown, connected = isLive || !wasLive, onViewTransfers, onDismiss)
        }
    }
}

@Composable
private fun Page(
    shown: SourcePickUi,
    connected: Boolean,
    onViewTransfers: () -> Unit,
    onDismiss: () -> Unit,
) {
    val (of, view, pick) = shown
    val isOther = view.otherSource != null
    var unavailableOpen by rememberSaveable { mutableStateOf(false) }
    var details by rememberSaveable { mutableStateOf<String?>(null) }
    // The song that opened the choice of another source.
    var returnTo by remember { mutableStateOf<String?>(null) }
    val leaveOther = { returnTo = pick.leaveOtherSource() }
    BackHandler(enabled = isOther, onBack = leaveOther)

    Column(
        Modifier
            .fixedHeight()
            .windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal)),
    ) {
        Head(
            title = stringResource(
                if (isOther) R.string.search_choose_other_source else R.string.search_download_options,
            ),
            view = view,
            pick = pick,
            onBack = if (isOther) leaveOther else onDismiss,
        )
        val sources = rememberLazyListState()
        val otherSources = key(isOther) { rememberLazyListState() }
        LazyColumn(
            state = if (isOther) otherSources else sources,
            contentPadding = PaddingValues(start = PageSide, end = PageSide, bottom = 16.dp),
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
        ) {
            if (of.reason != null && !isOther) {
                item(key = "reason") { Note(manualReason(of.reason), Modifier.padding(top = 4.dp)) }
            }
            item(key = "sources") {
                SourcesLine(view, unavailableOpen, onToggle = { unavailableOpen = !unavailableOpen })
            }
            if (unavailableOpen && view.unavailable.isNotEmpty()) {
                item(key = "unavailable") { Unavailable(view, connected, onAsk = pick::askAgain) }
            }
            items(view.cards, key = { it.key }) { card ->
                val isFirst = card.key == view.cards.first().key
                Column(Modifier.padding(top = if (isFirst) 0.dp else 12.dp)) {
                    if (card.startsLossy) {
                        Note(stringResource(R.string.search_lossy_from, card.service), Modifier.padding(bottom = 12.dp))
                    }
                    SourceCard(
                        card = card,
                        pick = pick,
                        sending = view.sending,
                        returnTo = returnTo.takeUnless { isOther },
                        onReturned = { returnTo = null },
                        onDetails = { details = card.key },
                    )
                }
            }
            if (view.nothingFound) {
                item(key = "nothing") { NothingFound(view, connected, onSearch = pick::searchAgain) }
            }
            if (view.earlier.isNotEmpty()) {
                item(key = "earlier") {
                    val above = if (view.nothingFound) 20.dp else 0.dp
                    Note(
                        stringResource(R.string.android_search_previous_matches),
                        Modifier.padding(top = above, bottom = 12.dp),
                    )
                }
                items(view.earlier, key = { "earlier ${it.key}" }) { card ->
                    EarlierCard(card, Modifier.padding(top = if (card == view.earlier.first()) 0.dp else 12.dp))
                }
            }
            if (view.leftOut == FfiPickLeftOut.LOSSY && !view.searching && (isOther || !view.nothingFound)) {
                item(key = "hidden") {
                    Note(stringResource(R.string.search_lossy_hidden_note), Modifier.padding(top = 12.dp))
                }
            }
            if (!isOther && !view.searching && !view.sending && !view.nothingFound) {
                item(key = "again") { SearchAgain(connected, onClick = pick::searchAgain) }
            }
        }
        if (isOther || !view.nothingFound) {
            DownloadOptionsBar(view, pick, connected, onCancel = leaveOther, onViewTransfers = onViewTransfers)
        }
    }
    view.cards.firstOrNull { it.key == details }?.let { SourceDetailsDialog(it, onClose = { details = null }) }
}

/** The main button keeps its place, whatever the page says. */
private fun Modifier.fixedHeight() = layout { measurable, constraints ->
    val height = (constraints.maxHeight - AboveSheet.roundToPx()).coerceAtLeast(0)
    val placeable = measurable.measure(constraints.copy(minHeight = height, maxHeight = height))
    layout(placeable.width, height) { placeable.place(0, 0) }
}

/** Takes up less room at its end than it is drawn in, so that its ink and not its box ends on the margin. */
internal fun Modifier.hangs(end: Dp) = layout { measurable, constraints ->
    val over = end.roundToPx()
    val placeable = measurable.measure(constraints.offset(horizontal = over))
    layout(placeable.width - over, placeable.height) { placeable.placeRelative(0, 0) }
}

/** Every line is [line] high, also the first and the last one. */
@Composable
internal fun pickText(size: Int, line: Float, weight: FontWeight = FontWeight.Normal): TextStyle =
    LocalSoulbeetTypography.current.bodySm.copy(
        fontSize = size.sp,
        lineHeight = line.sp,
        fontWeight = weight,
        lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
    )

@Composable
private fun Note(text: String, modifier: Modifier = Modifier) {
    Text(text, modifier, LocalSoulbeetColors.current.textSecondary, style = pickText(13, 19.5f))
}

@Composable
private fun Head(title: String, view: FfiPickView, pick: SourcePickHandleInterface, onBack: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val style = pickText(20, 24f, FontWeight.Bold).copy(letterSpacing = (-0.015).em)
    val hasFilters = view.otherSource == null && view.cards.isNotEmpty() || view.activeFilters > 0u
    Box(Modifier.fillMaxWidth()) {
        IconButton(onClick = onBack, modifier = Modifier.offset(x = 3.33.dp).size(48.dp)) {
            Icon(
                imageVector = Icons.AutoMirrored.Outlined.ArrowBack,
                contentDescription = stringResource(R.string.modal_back),
                tint = colors.textPrimary,
                modifier = Modifier.size(22.dp),
            )
        }
        BoxWithConstraints(Modifier.padding(start = 46.dp, end = PageSide)) {
            val room = maxWidth
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text(
                    text = title,
                    style = style,
                    color = colors.textPrimary,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() },
                )
                if (hasFilters) {
                    val titleWidth = measured(title, style)
                    Filters(view, pick, room = room - titleWidth - 8.dp)
                }
            }
        }
    }
}

@Composable
private fun measured(text: String, style: TextStyle): Dp {
    val width = rememberTextMeasurer().measure(text, style, softWrap = false).size.width
    return with(LocalDensity.current) { width.toDp() }
}

/** Only its icon stays when the words do not fit into [room]. */
@Composable
private fun Filters(view: FfiPickView, pick: SourcePickHandleInterface, room: Dp) {
    val colors = LocalSoulbeetColors.current
    var open by remember { mutableStateOf(false) }
    val active = view.activeFilters.toInt()
    val label = stringResource(R.string.search_filters)
    val name = if (active > 0) stringResource(R.string.search_filters_active, active.toString()) else label
    val style = pickText(15, 20f, FontWeight.SemiBold)
    val countWidth = if (active > 0) 28.dp else 0.dp
    val hasWords = measured(label, style) + countWidth + (16 + 18 + 8 + 16).dp <= room
    val tone = if (active > 0) colors.accentText else colors.textPrimary
    val count: @Composable (Modifier) -> Unit = { modifier ->
        if (active > 0) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = modifier
                    .size(20.dp)
                    .background(colors.accentText, SoulbeetShapes.full),
            ) {
                Text(active.toString(), style = pickText(12, 16f, FontWeight.Bold), color = colors.sunken)
            }
        }
    }
    Box {
        Surface(
            onClick = { open = true },
            shape = SoulbeetShapes.full,
            color = if (active > 0) colors.accentSurface else colors.surfaceHigh,
            border = BorderStroke(1.dp, if (active > 0) colors.accentText.copy(alpha = 0.45f) else colors.borderDefault),
            modifier = Modifier.semantics {
                contentDescription = name
                role = Role.DropdownList
            },
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                modifier = Modifier
                    .heightIn(min = 48.dp)
                    .widthIn(min = 48.dp)
                    .padding(horizontal = if (hasWords) 16.dp else 0.dp)
                    .clearAndSetSemantics {},
            ) {
                Icon(Icons.Outlined.Tune, contentDescription = null, tint = tone, modifier = Modifier.size(18.dp))
                if (hasWords) {
                    Text(label, style = style, color = tone, softWrap = false)
                    count(Modifier)
                }
            }
        }
        if (!hasWords) count(Modifier.align(Alignment.TopEnd).offset(y = (-6).dp))
        FilterMenu(open, view, pick, onClose = { open = false })
    }
}

@Composable
private fun FilterMenu(
    open: Boolean,
    view: FfiPickView,
    pick: SourcePickHandleInterface,
    onClose: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    DropdownMenu(
        expanded = open,
        onDismissRequest = onClose,
        shape = SoulbeetShapes.md,
        containerColor = colors.surfaceHigh,
        modifier = Modifier.width(280.dp),
    ) {
        MenuTitle(stringResource(R.string.search_sort_label))
        for (sort in FfiPickSort.entries) {
            MenuEntry(stringResource(sortName(sort)), isChosen = view.sort == sort) {
                onClose()
                pick.setSort(sort)
            }
        }
        HorizontalDivider(color = colors.borderDefault, modifier = Modifier.padding(vertical = 6.dp))
        MenuTitle(stringResource(R.string.downloads_label_source))
        MenuEntry(stringResource(R.string.search_filter_all), isChosen = view.service == null) {
            onClose()
            pick.setService(null)
        }
        for (service in view.services) {
            MenuEntry(service.name, isChosen = view.service == service.id, sources = service.sources.toInt()) {
                onClose()
                pick.setService(service.id)
            }
        }
    }
}

@Composable
private fun MenuTitle(text: String) {
    Text(
        text = text,
        style = pickText(12, 16f, FontWeight.Medium),
        color = LocalSoulbeetColors.current.textSecondary,
        modifier = Modifier
            .padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 4.dp)
            .semantics { heading() },
    )
}

@Composable
private fun MenuEntry(name: String, isChosen: Boolean, sources: Int? = null, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    DropdownMenuItem(
        text = { Text(name, style = pickText(14, 20f, FontWeight.Medium), color = colors.textPrimary) },
        leadingIcon = {
            if (isChosen) {
                Icon(Icons.Outlined.Check, null, Modifier.size(18.dp), tint = colors.accentText)
            }
        },
        trailingIcon = sources?.let {
            { Text(it.toString(), style = pickText(13, 19f), color = colors.textSecondary) }
        },
        contentPadding = PaddingValues(horizontal = 16.dp),
        onClick = onClick,
        modifier = Modifier.semantics {
            role = Role.RadioButton
            selected = isChosen
        },
    )
}

/** Always there, so that the sources do not move when the search ends. */
@Composable
private fun SourcesLine(view: FfiPickView, isOpen: Boolean, onToggle: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val style = pickText(13, 20f)
    val line = Modifier
        .fillMaxWidth()
        .heightIn(min = 48.dp)
        .padding(vertical = 8.dp)
    if (view.searching) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = line.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
        ) {
            CircularProgressIndicator(Modifier.size(16.dp), colors.textSecondary, strokeWidth = 2.dp)
            Text(stringResource(R.string.search_searching_sources), style = style, color = colors.textSecondary)
        }
        return
    }
    val missing = view.otherSource
    if (missing != null) {
        val isAlone = view.unavailable.isEmpty()
        Box(if (isAlone) line else Modifier.padding(top = 8.dp), contentAlignment = Alignment.CenterStart) {
            Text(forSongs(missing), style = pickText(14, 20f), color = colors.textSecondary)
        }
        if (isAlone) return
    }
    val canOpen = view.unavailable.isNotEmpty()
    val toggle = if (!canOpen) Modifier else {
        Modifier
            .clip(SoulbeetShapes.sm)
            .clickable(role = Role.Button, onClick = onToggle)
            .semantics {
                if (isOpen) {
                    collapse { onToggle(); true }
                } else {
                    expand { onToggle(); true }
                }
            }
    }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        modifier = toggle.then(line),
    ) {
        Text(sourcesLine(view), Modifier.weight(1f, fill = false), colors.textSecondary, style = style)
        if (canOpen) {
            Icon(
                imageVector = if (isOpen) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
                contentDescription = null,
                tint = colors.textSecondary,
                modifier = Modifier.size(16.dp),
            )
        }
    }
}

@Composable
private fun Unavailable(view: FfiPickView, connected: Boolean, onAsk: (String) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val noAnswer = stringResource(R.string.search_source_no_answer)
    val again = stringResource(R.string.downloads_try_again)
    Surface(
        shape = SoulbeetShapes.md,
        color = colors.surface,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.padding(bottom = 16.dp),
    ) {
        Column {
            view.unavailable.forEachIndexed { nth, service ->
                if (nth > 0) HorizontalDivider(color = colors.borderSubtle)
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .padding(horizontal = 15.dp),
                ) {
                    Text(
                        text = buildAnnotatedString {
                            withStyle(SpanStyle(colors.textPrimary, fontWeight = FontWeight.Medium)) { append(service.name) }
                            append(" · $noAnswer")
                        },
                        style = pickText(13, 19f),
                        color = colors.textSecondary,
                        modifier = Modifier.weight(1f),
                    )
                    WordButton(again, "$again: ${service.name}", connected) { onAsk(service.id) }
                }
            }
        }
    }
}

/** A word that is a button, as large as a finger. */
@Composable
internal fun WordButton(word: String, name: String, enabled: Boolean = true, onClick: () -> Unit) {
    Box(
        contentAlignment = Alignment.CenterEnd,
        modifier = Modifier
            .clip(SoulbeetShapes.sm)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = 48.dp)
            .widthIn(min = 48.dp)
            .alpha(if (enabled) 1f else 0.5f)
            .clearAndSetSemantics { contentDescription = name },
    ) {
        Text(
            text = word,
            style = pickText(13, 19f, FontWeight.Medium),
            color = LocalSoulbeetColors.current.textSecondary,
            softWrap = false,
        )
    }
}

@Composable
private fun NothingFound(view: FfiPickView, connected: Boolean, onSearch: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Surface(
        shape = SoulbeetShapes.md,
        color = colors.surface,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(15.dp)) {
            Column(Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }) {
                Text(nothingFoundTitle(view), style = pickText(15, 20.25f, FontWeight.SemiBold), color = colors.textPrimary)
                nothingFoundDetail(view)?.let { Note(it) }
            }
            // With another source to choose the button is in the bar.
            if (view.otherSource == null) {
                Button(
                    onClick = onSearch,
                    enabled = connected,
                    shape = SoulbeetShapes.full,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.leafSolid,
                        contentColor = colors.leafInk,
                        disabledContainerColor = colors.leafSolid,
                        disabledContentColor = colors.leafInk,
                    ),
                    contentPadding = PaddingValues(horizontal = 20.dp),
                    modifier = Modifier
                        .padding(top = 14.dp)
                        .heightIn(min = 48.dp)
                        .alpha(if (connected) 1f else 0.5f),
                ) {
                    Text(stringResource(R.string.android_search_search_again), style = pickText(15, 20f, FontWeight.SemiBold))
                }
            }
        }
    }
}

@Composable
private fun SearchAgain(connected: Boolean, onClick: () -> Unit) {
    Box(Modifier.fillMaxWidth().padding(top = 4.dp), contentAlignment = Alignment.Center) {
        TextButton(
            onClick = onClick,
            enabled = connected,
            modifier = Modifier
                .heightIn(min = 48.dp)
                .alpha(if (connected) 1f else 0.5f),
        ) {
            Text(
                text = stringResource(R.string.android_search_search_again),
                style = pickText(15, 20f, FontWeight.Medium),
                color = LocalSoulbeetColors.current.textSecondary,
            )
        }
    }
}
