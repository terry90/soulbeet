package org.soulbeet.app.ui.screens

import android.os.SystemClock
import android.text.format.DateFormat
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowForward
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Pause
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.NumberFormat
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.coroutines.delay
import org.soulbeet.app.R
import org.soulbeet.app.data.LibraryImportActions
import org.soulbeet.app.data.LibraryImportsUiState
import org.soulbeet.app.data.importRefusalText
import org.soulbeet.app.data.solvedText
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.MenuDivider
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.MenuTone
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiImportCard
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportMode
import org.soulbeet.core.FfiImportReason
import org.soulbeet.core.FfiImportSent
import org.soulbeet.core.FfiImportSong
import org.soulbeet.core.FfiImportStatus
import org.soulbeet.core.FfiOpenSongs
import org.soulbeet.core.FfiTransferAction

/** What the name of an import keeps beside its button, before the button gives up its word. */
private val NameWidth = 160.dp

/** What the dots take of a row beside the margin. */
private val DotsRoom = 36.dp

/** What its listener reads about an import or about a song of it. */
private class Read(val id: String, val dialog: @Composable (onClose: () -> Unit) -> Unit)

private fun LibraryImportsUiState.read(id: String?): Read? = cards.firstNotNullOfOrNull { card ->
    val song = card.open?.song
    when (id) {
        card.id -> Read(card.id) { ImportDetails(card, it) }
        song?.id -> song?.let { Read(it.id) { onClose -> SongDetails(it, onClose) } }
        else -> null
    }
}

/**
 * The imports of folders into the library: how far each one is, what arrived, and the songs that
 * need their listener, one at a time. Nothing while there are none. [onMoved] is told another
 * number whenever the cards become taller, lower or stand in another order.
 */
@Composable
internal fun LibraryImports(
    state: LibraryImportsUiState,
    actions: LibraryImportActions,
    modifier: Modifier = Modifier,
    onMoved: (Int) -> Unit = {},
) {
    // They stay, as they were last known, until they are closed. The card can go first.
    var readId by rememberSaveable { mutableStateOf<String?>(null) }
    var lastRead by remember { mutableStateOf<Read?>(null) }
    val read = state.read(readId) ?: lastRead?.takeIf { it.id == readId }
    SideEffect { lastRead = read }

    if (state.isThere) ImportSection(state, actions, onRead = { readId = it }, modifier, onMoved)
    LaunchedEffect(state.isThere) { if (!state.isThere) onMoved(0) }
    read?.dialog?.invoke { readId = null }
}

@Composable
private fun ImportSection(
    state: LibraryImportsUiState,
    actions: LibraryImportActions,
    onRead: (id: String) -> Unit,
    modifier: Modifier,
    onMoved: (Int) -> Unit,
) {
    val activity = LocalContext.current.findActivity()
    DisposableEffect(actions) {
        actions.show(true)
        // Who comes back can find another song in view, so turning the phone is not leaving.
        onDispose { if (activity?.isChangingConfigurations != true) actions.show(false) }
    }
    val said = solvedWords(state)
    val heading = remember { FocusRequester() }
    var focused by remember { mutableStateOf<String?>(null) }
    val ids = state.cards.map { it.id }
    val hadFocus = remember(ids) { focused }
    LaunchedEffect(ids) { if (hadFocus != null && hadFocus !in ids) heading.requestFocusIfPresent() }
    var height by remember { mutableIntStateOf(0) }
    LaunchedEffect(height, ids) { onMoved(31 * ids.hashCode() + height) }
    BoxWithConstraints(modifier.fillMaxWidth().onSizeChanged { height = it.height }) {
        val listWidth = maxWidth
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            val title = stringResource(R.string.activity_library_imports)
            Text(
                text = title,
                style = LocalSoulbeetTypography.current.titleMd,
                color = LocalSoulbeetColors.current.textPrimary,
                // What was said outlives the card it was about.
                modifier = Modifier.focusRequester(heading).focusable().semantics {
                    heading()
                    liveRegion = LiveRegionMode.Polite
                    if (said.isNotEmpty()) contentDescription = "$title. $said"
                },
            )
            state.refused?.takeIf { state.couldNotRead }?.let { refusal ->
                Card {
                    CouldNotRead(
                        refusal = when {
                            state.cards.isEmpty() -> stringResource(importRefusalText(refusal))
                            else -> stringResource(R.string.activity_refresh_failed)
                        },
                        title = title,
                        isWide = listWidth >= WideList,
                        isBusy = state.isRefreshing,
                        onAgain = actions::refresh,
                        modifier = Modifier.padding(horizontal = cardMargin(listWidth >= WideList), vertical = 14.dp),
                    )
                }
            }
            state.cards.forEach { card ->
                key(card.id) {
                    ImportCard(
                        card = card,
                        state = state,
                        listWidth = listWidth,
                        actions = actions,
                        onRead = onRead,
                        onFocus = { has -> if (has) focused = card.id else if (focused == card.id) focused = null },
                    )
                }
            }
        }
    }
}

/** What became of the song that was dealt with last, and the place of the next one. None from before the list was opened. */
@Composable
private fun solvedWords(state: LibraryImportsUiState): String {
    val toldBefore = remember { state.solved }
    val solved = state.solved
    if (solved == null || solved == toldBefore) return ""
    val open = state.cards.find { it.id == solved.importId }?.open?.takeIf { it.hasPlace }
    val now = listOfNotNull(
        stringResource(solvedText(solved), solved.title),
        open?.let { stringResource(R.string.activity_place_of, it.place.toString(), it.total.toString()) },
    ).joinToString(" ")
    return remember(solved) { now }
}

@Composable
private fun Card(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier.fillMaxWidth(),
        content = content,
    )
}

/** Stands where the first import would, while nobody knows whether there is one. */
@Composable
internal fun LoadingImports() = Card { LoadLine(R.string.activity_loading_imports, Modifier.padding(14.dp)) }

/** Why nothing of an import can be changed now. */
@Composable
private fun LibraryImportsUiState.whyHeld(): String? = when {
    !isHeld -> null
    couldNotRead -> stringResource(R.string.activity_refresh_failed)
    else -> stringResource(R.string.downloads_reconnecting)
}

/** Says to those who do not see that a button is dimmed why it is. */
private fun Modifier.saysWhy(held: String?) = if (held == null) this else semantics { stateDescription = held }

@Composable
private fun ImportCard(
    card: FfiImportCard,
    state: LibraryImportsUiState,
    listWidth: Dp,
    actions: LibraryImportActions,
    onRead: (id: String) -> Unit,
    onFocus: (Boolean) -> Unit,
) {
    val margin = cardMargin(listWidth >= WideList)
    var asksCancel by rememberSaveable { mutableStateOf(false) }
    val name = remember { FocusRequester() }
    var hasFocus by remember { mutableStateOf(false) }
    val open = card.open

    Card(
        Modifier.onFocusChanged {
            hasFocus = it.hasFocus
            onFocus(it.hasFocus)
        },
    ) {
        Column {
            Column(
                Modifier.padding(start = margin, top = 14.dp, end = margin, bottom = if (open == null) 14.dp else 0.dp),
            ) {
                Summary(
                    card = card,
                    state = state,
                    listWidth = listWidth,
                    margin = margin,
                    name = name,
                    onControl = { actions.control(card, it) },
                    onDetails = { onRead(card.id) },
                    onCancel = { asksCancel = true },
                )
                if (open != null) OpenHead(card, open, isWide = listWidth >= WideList, margin, actions)
            }
            if (open != null) OpenSong(card, open, state, listWidth, margin, actions, onRead)
        }
    }
    // The song that was dealt with goes, and its button with the focus.
    val first = remember { card.turn }
    val hadFocus = remember(card.turn) { hasFocus }
    LaunchedEffect(card.turn) {
        if (hadFocus && card.turn != first && open?.song == null) name.requestFocusIfPresent()
    }

    if (asksCancel && card.canCancel) {
        CancelQuestion(
            card = card,
            canConfirm = !state.isHeld,
            onConfirm = {
                asksCancel = false
                actions.control(card, FfiImportControl.CANCEL)
            },
            onClose = { asksCancel = false },
        )
    }
}

@Composable
private fun Summary(
    card: FfiImportCard,
    state: LibraryImportsUiState,
    listWidth: Dp,
    margin: Dp,
    name: FocusRequester,
    onControl: (FfiImportControl) -> Unit,
    onDetails: () -> Unit,
    onCancel: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val line = type.bodySm.inLinesOf(19.5.sp)
    val arrived = arrived(card).joinToString(" · ")
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier.heightIn(min = 48.dp),
    ) {
        Column(Modifier.weight(1f)) {
            ImportName(card, Modifier.focusRequester(name).focusable())
            val hasFailed = card.status == FfiImportStatus.FAILED
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (hasFailed) {
                    Icon(
                        imageVector = Icons.Outlined.ErrorOutline,
                        contentDescription = null,
                        tint = colors.crimsonText,
                        modifier = Modifier.padding(top = 2.75.dp).size(14.dp),
                    )
                }
                StatusLine(card, isOld = state.isHeld, style = line)
            }
            if (hasFailed) {
                Text(stringResource(R.string.activity_import_stopped), style = line, color = colors.textPrimary)
            }
            if (card.bar == null && arrived.isNotEmpty()) Text(arrived, style = line, color = colors.textPrimary)
        }
        val held = state.whyHeld() ?: when (card.asked) {
            FfiImportControl.CANCEL -> stringResource(R.string.activity_being_cancelled)
            else -> null
        }
        card.control?.let { control ->
            ControlButton(
                control = control,
                folder = card.from,
                isBusy = card.asked == control,
                held = held,
                isWide = listWidth >= WideList,
                room = listWidth - margin - DotsRoom - 12.dp - NameWidth,
                onClick = { onControl(control) },
            )
        }
        RowDots(card.from, margin) {
            MenuEntry(Icons.Outlined.Info, stringResource(R.string.downloads_diag_details), onDetails)
            if (card.canCancel) {
                MenuDivider()
                MenuEntry(
                    icon = Icons.Outlined.Close,
                    label = stringResource(R.string.activity_cancel_remaining),
                    onClick = onCancel,
                    hint = stringResource(R.string.activity_cancel_remaining_hint),
                    tone = MenuTone.DANGER,
                    enabled = !state.isHeld && card.asked == null,
                )
            }
        }
    }
    val refusal = state.refusal(card)
    val isOld = isOldRefusal(refusal)
    refusal?.let { TransferReason(it, isOld, Modifier.padding(top = 10.dp)) }
    card.bar?.let { bar ->
        val label = stringResource(R.string.activity_progress_aria)
        Box(
            Modifier
                .padding(top = 14.dp)
                .fillMaxWidth()
                .height(4.dp)
                .background(colors.surfaceHighest, SoulbeetShapes.full)
                .semantics {
                    contentDescription = label
                    progressBarRangeInfo = ProgressBarRangeInfo(bar.percent.toFloat(), 0f..100f)
                },
        ) {
            Box(
                Modifier
                    .fillMaxWidth(bar.percent.toInt() / 100f)
                    .fillMaxHeight()
                    .background(
                        if (bar.moves && !state.isHeld) colors.leafSolid else colors.textMuted,
                        SoulbeetShapes.full,
                    ),
            )
        }
        if (arrived.isNotEmpty()) {
            Text(arrived, Modifier.padding(top = 10.dp), style = line, color = colors.textPrimary)
        }
    }
}

@Composable
private fun ImportName(card: FfiImportCard, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold).inLinesOf(20.25.sp)
    val arrow = "arrow"
    Text(
        text = buildAnnotatedString {
            append(card.from)
            card.to?.let {
                append(' ')
                appendInlineContent(arrow, "→")
                // It stays with the folder it leads to.
                append('\u00A0')
                append(it)
            }
        },
        inlineContent = mapOf(
            arrow to InlineTextContent(Placeholder(16.sp, 14.sp, PlaceholderVerticalAlign.TextCenter)) {
                Icon(
                    imageVector = Icons.AutoMirrored.Outlined.ArrowForward,
                    contentDescription = null,
                    tint = colors.textSecondary,
                    modifier = Modifier.size(with(LocalDensity.current) { 14.sp.toDp() }),
                )
            },
        ),
        style = style,
        color = colors.textPrimary,
        modifier = modifier.semantics { heading() },
    )
}

/** Pause or Resume, as wide as the longer of them. A circle with the icon where they do not fit into [room]. */
@Composable
private fun ControlButton(
    control: FfiImportControl,
    folder: String,
    isBusy: Boolean,
    /** Why it cannot be pressed now. */
    held: String?,
    isWide: Boolean,
    room: Dp,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold)
    val words = listOf(R.string.activity_pause, R.string.activity_resume).map { stringResource(it) }
    val resumes = control == FfiImportControl.RESUME
    val word = words[if (resumes) 1 else 0]
    val name = stringResource(if (resumes) R.string.activity_resume_import else R.string.activity_pause_import)
    val needs = words.maxOf { textWidth(it, style) } + 40.dp
    val isCircle = !isWide && needs > room
    Button(
        // It keeps its colours, and the focus, while it waits.
        onClick = { if (!isBusy && held == null) onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = colors.surfaceHigh,
            contentColor = colors.textPrimary,
        ),
        border = BorderStroke(1.dp, colors.borderDefault),
        contentPadding = if (isCircle) PaddingValues() else PaddingValues(horizontal = 20.dp, vertical = 8.dp),
        modifier = Modifier
            .then(if (isCircle) Modifier.size(48.dp) else Modifier)
            .heightIn(min = 48.dp)
            .semantics {
                contentDescription = "$name: $folder"
                if (isBusy) disabled()
            }
            .saysWhy(held)
            .heldBack(held != null),
    ) {
        when {
            !isCircle -> Box(contentAlignment = Alignment.Center) {
                for (each in words) {
                    ChangingWords(listOf(each), if (each == word && !isBusy) each else "", style = style)
                    // The spinner takes its room from the ends of the button.
                    ChangingWords(
                        words = emptyList(),
                        showing = if (each == word && isBusy) each else "",
                        modifier = Modifier.reachesOver(start = 13.dp, end = 13.dp, vertical = 0.dp),
                        working = each,
                        style = style,
                    )
                }
                if (isWide) MainButtonRoom(style)
            }
            isBusy -> CircularProgressIndicator(
                color = colors.textPrimary,
                strokeWidth = 2.dp,
                modifier = Modifier.size(18.dp),
            )
            else -> Icon(
                imageVector = if (resumes) Icons.Outlined.PlayArrow else Icons.Outlined.Pause,
                contentDescription = null,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

/** The song that is shown, or what stands in its place until it is there. */
@Composable
private fun OpenSong(
    card: FfiImportCard,
    open: FfiOpenSongs,
    state: LibraryImportsUiState,
    listWidth: Dp,
    margin: Dp,
    actions: LibraryImportActions,
    onRead: (id: String) -> Unit,
) {
    val isWide = listWidth >= WideList
    // The arrows above bring their own air.
    val above = if (open.hasPlace && (!open.hasBoth || !isWide)) 0.dp else 14.dp
    val song = open.song
    if (song != null) SongRow(card, open, song, state, isWide, listWidth - margin * 2, margin, above, actions, onRead)
    val inside = Modifier.padding(start = margin, top = if (song == null) above else 0.dp, end = margin, bottom = 14.dp)
    val refused = open.loadRefused
    if (refused != null) {
        CouldNotRead(
            refusal = stringResource(importRefusalText(refused)),
            title = card.from,
            isWide = isWide,
            held = state.whyHeld(),
            onAgain = { actions.readAgain(card) },
            modifier = inside,
        )
    } else if (song == null) {
        LoadLine(R.string.activity_loading_items, inside.heightIn(min = 44.dp))
    }
}

/** Why something is not there, and the button that asks for it again. */
@Composable
private fun CouldNotRead(
    refusal: String,
    title: String,
    isWide: Boolean,
    onAgain: () -> Unit,
    modifier: Modifier,
    isBusy: Boolean = false,
    /** Why it cannot be asked for now. */
    held: String? = null,
) {
    val again: @Composable (Modifier) -> Unit = { AgainButton(title, isWide, isBusy, held, onAgain, it) }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            modifier = Modifier.heightIn(min = 44.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                modifier = Modifier.weight(1f).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
            ) {
                val colors = LocalSoulbeetColors.current
                Icon(Icons.Outlined.ErrorOutline, contentDescription = null, Modifier.size(16.dp), colors.crimsonText)
                Text(refusal, style = LocalSoulbeetTypography.current.bodySm, color = colors.textPrimary)
            }
            if (isWide) again(Modifier)
        }
        if (!isWide) again(Modifier.fillMaxWidth())
    }
}

@Composable
private fun AgainButton(
    title: String,
    isWide: Boolean,
    isBusy: Boolean,
    held: String?,
    onClick: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold)
    val word = stringResource(R.string.downloads_try_again)
    Button(
        // It keeps its colours, and the focus, while it waits.
        onClick = { if (!isBusy && held == null) onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(containerColor = colors.surfaceHigh, contentColor = colors.textPrimary),
        border = BorderStroke(1.dp, colors.borderDefault),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 8.dp),
        modifier = modifier
            .heightIn(min = 48.dp)
            .semantics {
                contentDescription = "$word: $title"
                if (isBusy) disabled()
            }
            .saysWhy(held)
            .heldBack(held != null),
    ) {
        Box(contentAlignment = Alignment.Center) {
            ChangingWords(emptyList(), word, working = word.takeIf { isBusy }, style = style)
            if (isWide) MainButtonRoom(style)
        }
    }
}

@Composable
private fun LoadLine(@StringRes text: Int, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        modifier = modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
    ) {
        CircularProgressIndicator(Modifier.size(16.dp), color = colors.textSecondary, strokeWidth = 2.dp)
        Text(stringResource(text), style = LocalSoulbeetTypography.current.bodySm, color = colors.textSecondary)
    }
}

@Composable
private fun SongRow(
    card: FfiImportCard,
    open: FfiOpenSongs,
    song: FfiImportSong,
    state: LibraryImportsUiState,
    isWide: Boolean,
    /** Of what is inside the margins. */
    width: Dp,
    margin: Dp,
    above: Dp,
    actions: LibraryImportActions,
    onRead: (id: String) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val line = type.bodySm.inLinesOf(19.5.sp)
    var showsMatches by rememberSaveable(song.id) { mutableStateOf(false) }
    val openDraft = state.drafts[song.id].takeIf { showsMatches }
    val isOpen = openDraft != null
    // Another look can have found other matches meanwhile.
    LaunchedEffect(song.choices) { if (openDraft != null) actions.findMatches(card, song) }
    // While the picker is open, an answer to what was asked in it stands in it.
    val isInside = openDraft?.asked != null
    val seconds = secondsLeft(song.readyInMs?.let { state.cameAtMs + it.toLong() })
    val refusal = state.refusal(song)
    val isOld = isOldRefusal(refusal)
    val isSent = song.sent != null
    val held = state.whyHeld() ?: when {
        open.isStale -> stringResource(R.string.activity_refresh_failed)
        open.waitsForAnother -> stringResource(R.string.activity_another_song_first)
        else -> null
    }
    val start = { action: FfiTransferAction ->
        when (action) {
            FfiTransferAction.TRY_AGAIN, FfiTransferAction.MATCH_AGAIN ->
                actions.import(card, song, FfiImportChoice.Auto)
            FfiTransferAction.CURRENT_TAGS -> actions.import(card, song, FfiImportChoice.AsIs)
            FfiTransferAction.CHOOSE_MATCH, FfiTransferAction.EDIT_TAGS -> {
                actions.findMatches(card, song)
                showsMatches = true
            }
            FfiTransferAction.DETAILS -> onRead(song.id)
            FfiTransferAction.REMOVE_FROM_LIST -> actions.remove(card, song)
            // Only for downloads.
            FfiTransferAction.PICK_SOURCE,
            FfiTransferAction.CHECK_LIBRARY,
            FfiTransferAction.STOP_DOWNLOADS,
            FfiTransferAction.DISCARD,
            -> {}
        }
    }
    // While its matches show, the button is about them.
    val main = song.main?.let { if (isOpen) FfiTransferAction.CHOOSE_MATCH else it }
    val onlyShows = main == FfiTransferAction.DETAILS
    // Hiding the matches changes nothing.
    val buttonHeld = held.takeIf { !isOpen && !onlyShows }
    val button: (@Composable (Modifier) -> Unit)? = song.main?.let { action ->
        { room ->
            MainButton(
                action = action,
                title = song.title,
                isKept = true,
                isFinding = false,
                isOpen = isOpen,
                isImporting = song.sent == FfiImportSent.IMPORT,
                sharesWidth = isWide,
                width = width,
                isHeld = buttonHeld != null,
                isRemoving = song.sent == FfiImportSent.REMOVE,
                seconds = seconds.takeIf { !isOpen && action == FfiTransferAction.TRY_AGAIN },
                onClick = { if (isOpen) showsMatches = false else start(action) },
                modifier = room.saysWhy(buttonHeld),
            )
        }
    }
    // The picker starts with air of its own.
    val below = if (isOpen) 0.dp else 14.dp
    Column(Modifier.padding(start = margin, top = above, end = margin, bottom = below)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Tile(song.isAlbum)
            Column(Modifier.weight(1f)) {
                Text(
                    text = song.title,
                    style = type.body.copy(fontWeight = FontWeight.SemiBold).inLinesOf(20.25.sp),
                    color = colors.textPrimary,
                )
                Text(songLine(song), style = line, color = colors.textSecondary)
                Text(stringResource(reasonText(song.reason)), style = line, color = colors.textPrimary)
            }
            if (isWide) button?.invoke(Modifier)
            RowMenu(
                title = song.title,
                menu = song.menu.filter { it != main },
                held = if (held != null) song.menu - FfiTransferAction.DETAILS else emptyList(),
                sent = if (isSent) song.menu.toSet() - FfiTransferAction.DETAILS else emptySet(),
                margin = margin,
                onPick = start,
            )
        }
        if (!isWide && button != null) {
            Spacer(Modifier.size(14.dp))
            button(Modifier.fillMaxWidth())
        }
        if (refusal != null && !isInside) {
            // In a wide row it starts where the text does.
            TransferReason(refusal, isOld, Modifier.padding(start = if (isWide) 56.dp else 0.dp, top = 10.dp))
        }
    }
    if (openDraft != null) {
        MatchPicker(
            draft = openDraft,
            locks = PickerLocks(busy = isSent, heldBack = held != null),
            isWide = isWide,
            // They come with the song.
            reload = null,
            refusal = refusal?.takeIf { isInside },
            isRefusalOld = isOld,
            actions = MatchPickerActions(
                edit = { actions.editMatches(song, it) },
                import = { actions.import(card, song, it) },
                loadAgain = {},
            ),
            modifier = Modifier.padding(horizontal = margin),
        )
    }
}

@Composable
private fun SongDetails(song: FfiImportSong, onClose: () -> Unit) = DetailsDialog(
    title = song.title,
    facts = listOf(
        R.string.downloads_label_result to listOfNotNull(stringResource(reasonText(song.reason)), song.said),
        R.string.downloads_label_file to listOf(song.sourcePath),
    ),
    output = song.output,
    onClose = onClose,
)

@Composable
private fun ImportDetails(card: FfiImportCard, onClose: () -> Unit) {
    val details = card.details
    val locale = LocalConfiguration.current.locales[0]
    val started = localTime(details.started)?.let {
        "${day(it, locale)}, ${it.format(DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT))}"
    }
    DetailsDialog(
        title = card.from,
        facts = listOf(
            R.string.downloads_label_result to listOfNotNull(details.error),
            R.string.activity_label_mode to listOf(stringResource(modeLabel(details.mode))),
            R.string.activity_label_started to listOf(started ?: details.started),
            R.string.activity_label_units to listOf(number(details.units, locale)),
            R.string.activity_label_files to listOf(number(details.files, locale)),
            R.string.activity_label_from to listOf(details.from),
            R.string.activity_label_to to listOf(details.to),
            R.string.activity_label_import_id to listOf(card.id),
        ),
        output = null,
        onClose = onClose,
    )
}

/** What is imported stays, and no file is deleted. Going on is the first answer. */
@Composable
private fun CancelQuestion(card: FfiImportCard, canConfirm: Boolean, onConfirm: () -> Unit, onClose: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val keep = remember { FocusRequester() }
    val answers = type.body.copy(fontWeight = FontWeight.SemiBold)
    val isPaused = card.status == FfiImportStatus.PAUSED
    val keeps = listOf(R.string.activity_keep_importing, R.string.activity_keep_paused).map { stringResource(it) }
    // The press that opened the question can be one of two.
    val foot = remember { PressPlace().apply { press() } }
    AlertDialog(
        onDismissRequest = onClose,
        containerColor = colors.surfaceHigh,
        title = {
            Text(
                text = stringResource(R.string.activity_cancel_remaining_from, card.from),
                style = type.titleMd,
                color = colors.textPrimary,
            )
        },
        text = {
            Text(
                text = stringResource(R.string.activity_cancel_remaining_text),
                style = type.bodySm,
                color = colors.textSecondary,
                modifier = Modifier.verticalScroll(rememberScrollState()),
            )
        },
        confirmButton = {
            Buttons(
                // An import that is paused meanwhile does not move the answers.
                first = keeps,
                second = listOf(stringResource(R.string.activity_cancel_remaining_confirm)),
                hasSecond = true,
                style = answers,
            ) { isFirst, words, width ->
                if (isFirst) {
                    CloseButton(keeps[if (isPaused) 1 else 0], onClose, width.focusRequester(keep), words = words)
                    LaunchedEffect(Unit) { keep.requestFocusIfPresent() }
                } else {
                    SeriousButton(words.first(), { if (foot.press() && canConfirm) onConfirm() }, width.heldBack(!canConfirm))
                }
            }
        },
    )
}

/** The whole seconds until [readyAtMs], if there are any left. */
@Composable
private fun secondsLeft(readyAtMs: Long?): Long? {
    if (readyAtMs == null) return null
    var now by remember(readyAtMs) { mutableLongStateOf(SystemClock.elapsedRealtime()) }
    LaunchedEffect(readyAtMs) {
        while (now < readyAtMs) {
            delay(1_000)
            now = SystemClock.elapsedRealtime()
        }
    }
    return ((readyAtMs - now + 999) / 1_000).takeIf { it > 0 }
}

@Composable
internal fun textWidth(text: String, style: TextStyle): Dp {
    val measured = rememberTextMeasurer().measure(text, style, softWrap = false).size.width
    return with(LocalDensity.current) { measured.toDp() }
}

/** Where an import stands, in the room of the longer of what it says now and once that is old. */
@Composable
private fun StatusLine(card: FfiImportCard, isOld: Boolean, style: TextStyle) {
    val (now, last) = statusTexts(card)
    // One that is over does not go on meanwhile.
    val showsLast = isOld && card.canCancel
    Box {
        for (text in if (card.canCancel) listOf(now, last) else listOf(now)) {
            val isShown = text == if (showsLast) last else now
            Text(
                text = text,
                style = style,
                color = LocalSoulbeetColors.current.textSecondary,
                modifier = if (isShown) Modifier else Modifier.alpha(0f).clearAndSetSemantics {},
            )
        }
    }
}

/** Where an import stands, and where it stood last. */
@Composable
private fun statusTexts(card: FfiImportCard): Pair<String, String> {
    val locale = LocalConfiguration.current.locales[0]
    val status = stringResource(
        when (card.status) {
            FfiImportStatus.QUEUED -> R.string.downloads_state_queued
            FfiImportStatus.RUNNING -> R.string.activity_status_running
            FfiImportStatus.PAUSED -> R.string.activity_status_paused
            FfiImportStatus.COMPLETED -> R.string.downloads_state_completed
            FfiImportStatus.CANCELLED -> R.string.downloads_state_cancelled
            FfiImportStatus.FAILED -> R.string.downloads_state_failed
        },
    )
    val started = card.started?.let(::localTime)?.let { day(it, locale) }
    val since = { far: String -> listOfNotNull(started, far).joinToString(" · ") }
    val total = card.total ?: return since(status) to since(stringResource(R.string.activity_last_update))
    val (done, all) = number(card.done, locale) to number(total, locale)
    return since(stringResource(R.string.activity_batch_progress, status, done, all)) to
        since(stringResource(R.string.activity_last_update_progress, done, all))
}

/** What arrived, part by part. */
@Composable
private fun arrived(card: FfiImportCard): List<String> {
    val locale = LocalConfiguration.current.locales[0]
    @Composable
    fun count(id: Int, count: ULong) = pluralStringResource(id, count.toInt(), number(count, locale))
    return listOfNotNull(
        if (card.status == FfiImportStatus.QUEUED) null else count(R.plurals.activity_count_imported, card.imported),
        if (card.skipped == 0uL) null else count(R.plurals.activity_count_skipped, card.skipped),
        if (card.alreadyIndexed == 0uL) null else count(R.plurals.activity_count_already_indexed, card.alreadyIndexed),
    )
}

@Composable
private fun songLine(song: FfiImportSong): String = when {
    song.isAlbum -> pluralStringResource(R.plurals.activity_album_n_tracks, song.files.toInt(), song.files.toInt())
    else -> stringResource(R.string.activity_single_track)
}

@StringRes
private fun reasonText(reason: FfiImportReason): Int = when (reason) {
    FfiImportReason.LOOKUP_DOWN -> R.string.activity_reason_lookup_down
    FfiImportReason.NO_MATCH -> R.string.activity_reason_no_match
    FfiImportReason.REST_OF_ALBUM -> R.string.activity_reason_rest_of_album
    FfiImportReason.MISSING_TAGS -> R.string.activity_reason_missing_tags
    FfiImportReason.RELEASE_UNFIT -> R.string.activity_reason_release_unfit
    FfiImportReason.FOLDER_READ_ONLY -> R.string.activity_reason_folder_read_only
    FfiImportReason.DISK_FULL -> R.string.downloads_problem_disk_full
    FfiImportReason.FILES_GONE -> R.string.activity_reason_files_gone
    FfiImportReason.FILES_CHANGED -> R.string.activity_reason_files_changed
    FfiImportReason.NO_MUSIC -> R.string.activity_reason_no_music
    FfiImportReason.IMPORTER_BROKEN -> R.string.activity_reason_importer_broken
    FfiImportReason.NOT_ADDED -> R.string.downloads_problem_not_added
}

@StringRes
private fun modeLabel(mode: FfiImportMode): Int = when (mode) {
    FfiImportMode.TAG_AND_ORGANIZE -> R.string.settings_import_mode_organize_title
    FfiImportMode.TAG_IN_PLACE -> R.string.settings_import_mode_tag_in_place_title
    FfiImportMode.REGISTER_AS_IS -> R.string.settings_import_mode_register_title
    FfiImportMode.ENRICH_IN_PLACE -> R.string.settings_import_mode_enrich_title
}

private fun number(value: ULong, locale: Locale): String = NumberFormat.getIntegerInstance(locale).format(value.toLong())

/** The server writes times as `2026-12-22 09:41:00`, in UTC. */
private fun localTime(raw: String): ZonedDateTime? = runCatching {
    LocalDateTime.parse(raw, DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm:ss", Locale.ROOT))
        .atOffset(ZoneOffset.UTC)
        .atZoneSameInstant(ZoneId.systemDefault())
}.getOrNull()

private fun day(time: ZonedDateTime, locale: Locale): String =
    time.format(DateTimeFormatter.ofPattern(DateFormat.getBestDateTimePattern(locale, "MMMd"), locale))
