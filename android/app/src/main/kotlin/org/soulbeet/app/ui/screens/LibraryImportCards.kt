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
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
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
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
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

/**
 * The imports of folders into the library: how far each one is, what arrived, and the songs that
 * need their listener, one at a time.
 */
@Composable
internal fun LibraryImports(state: LibraryImportsUiState, actions: LibraryImportActions, modifier: Modifier = Modifier) {
    val activity = LocalContext.current.findActivity()
    DisposableEffect(actions) {
        actions.show(true)
        // Who comes back can find another song in view, so turning the phone is not leaving.
        onDispose { if (activity?.isChangingConfigurations != true) actions.show(false) }
    }
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val listWidth = maxWidth
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                text = stringResource(R.string.activity_library_imports),
                style = LocalSoulbeetTypography.current.titleMd,
                color = LocalSoulbeetColors.current.textPrimary,
                modifier = Modifier.semantics { heading() },
            )
            state.cards.forEach { card ->
                key(card.id) { ImportCard(card, state, listWidth, actions) }
            }
        }
    }
}

@Composable
private fun ImportCard(
    card: FfiImportCard,
    state: LibraryImportsUiState,
    listWidth: Dp,
    actions: LibraryImportActions,
) {
    val colors = LocalSoulbeetColors.current
    val margin = if (listWidth >= WideList) 16.dp else 14.dp
    var showsDetails by rememberSaveable { mutableStateOf(false) }
    var asksCancel by rememberSaveable { mutableStateOf(false) }
    val name = remember { FocusRequester() }
    var hasFocus by remember { mutableStateOf(false) }
    val open = card.open

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth().onFocusChanged { hasFocus = it.hasFocus },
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
                    onDetails = { showsDetails = true },
                    onCancel = { asksCancel = true },
                )
                if (open != null) OpenHead(card, open, isWide = listWidth >= WideList, margin, actions)
            }
            if (open != null) OpenSong(card, open, state, listWidth, margin, actions)
        }
    }
    AfterATurn(card, hadFocus = remember(card.turn) { hasFocus }, name)

    if (showsDetails) ImportDetails(card, onClose = { showsDetails = false })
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

/** Says what is left once a song was dealt with, and keeps the focus on the card. */
@Composable
private fun AfterATurn(card: FfiImportCard, hadFocus: Boolean, name: FocusRequester) {
    val first = rememberSaveable { card.turn.toLong() }
    val open = card.open
    if (card.turn.toLong() == first) return
    LaunchedEffect(card.turn) { if (hadFocus && open == null) name.requestFocusIfPresent() }
    val total = open?.let { it.needsMatch + it.failed }?.takeIf { it > 1uL }
    val now = listOfNotNull(
        arrived(card).joinToString(" · "),
        open?.let { kindLabel(it.kind, card.isRegisterOnly) },
        total?.let { stringResource(R.string.activity_place_of, open.place.toString(), it.toString()) },
    ).joinToString(" · ")
    val said = remember(card.turn) { now }
    Box(
        Modifier.semantics {
            liveRegion = LiveRegionMode.Polite
            contentDescription = said
        },
    )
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
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                val hasFailed = card.status == FfiImportStatus.FAILED
                if (hasFailed) {
                    Icon(
                        imageVector = Icons.Outlined.ErrorOutline,
                        contentDescription = null,
                        tint = colors.crimsonText,
                        modifier = Modifier.padding(top = 2.75.dp).size(14.dp),
                    )
                }
                Column {
                    Text(statusText(card, state.isOffline), style = line, color = colors.textSecondary)
                    if (hasFailed) {
                        Text(stringResource(R.string.activity_import_stopped), style = line, color = colors.textPrimary)
                    }
                }
            }
            if (card.bar == null && arrived.isNotEmpty()) Text(arrived, style = line, color = colors.textPrimary)
        }
        card.control?.let { control ->
            ControlButton(
                control = control,
                folder = card.from,
                isBusy = card.asked == control,
                isHeld = state.isHeld || card.asked == FfiImportControl.CANCEL,
                isWide = listWidth >= WideList,
                room = listWidth - margin - DotsRoom - 12.dp - NameWidth,
                onClick = { onControl(control) },
            )
        }
        DotsMenu(card.from, margin) { close ->
            MenuItem(ActionFace(R.string.downloads_diag_details, Icons.Outlined.Info), enabled = true) {
                close()
                onDetails()
            }
            if (card.canCancel) {
                MenuDivider()
                MenuItem(
                    face = ActionFace(
                        R.string.activity_cancel_remaining,
                        Icons.Outlined.Close,
                        R.string.activity_cancel_remaining_hint,
                    ),
                    enabled = !state.isHeld && card.asked == null,
                    isSerious = true,
                ) {
                    close()
                    onCancel()
                }
            }
        }
    }
    state.refusal(card)?.let { TransferReason(it, Modifier.padding(top = 10.dp)) }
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
                        if (bar.moves && !state.isOffline) colors.leafSolid else colors.textMuted,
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
                    modifier = Modifier.size(14.dp),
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
    isHeld: Boolean,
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
        onClick = { if (!isBusy && !isHeld) onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = colors.surfaceHigh,
            contentColor = colors.textPrimary,
        ),
        border = BorderStroke(1.dp, colors.borderDefault),
        contentPadding = if (isCircle) PaddingValues() else PaddingValues(horizontal = 20.dp, vertical = 8.dp),
        modifier = Modifier
            .then(if (isCircle) Modifier.size(48.dp) else Modifier.widthIn(min = if (isWide) 200.dp else 0.dp))
            .heightIn(min = 48.dp)
            .semantics {
                contentDescription = "$name: $folder"
                if (isBusy) disabled()
            }
            .heldBack(isHeld),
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
                if (isWide) ImportButtonRoom(style)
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
) {
    val isWide = listWidth >= WideList
    // The arrows above bring their own air.
    val above = if (open.hasPlace && (!open.hasBoth || !isWide)) 0.dp else 14.dp
    val song = open.song
    if (song != null) {
        SongRow(card, song, state, isWide, margin, above, actions)
        return
    }
    val inside = Modifier.padding(start = margin, top = above, end = margin, bottom = 14.dp)
    val again: @Composable (Modifier) -> Unit = {
        MainButton(
            action = FfiTransferAction.TRY_AGAIN,
            title = card.from,
            isKept = true,
            isRemoving = false,
            isFinding = false,
            isOpen = false,
            isImporting = false,
            isHeld = state.isHeld,
            onClick = { actions.readAgain(card) },
            modifier = it,
        )
    }
    val refused = open.loadRefused
    Column(inside, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            modifier = Modifier.heightIn(min = 44.dp),
        ) {
            LoadLine(refused?.let { stringResource(importRefusalText(it)) }, Modifier.weight(1f))
            if (refused != null && isWide) again(Modifier.widthIn(min = 200.dp))
        }
        if (refused != null && !isWide) again(Modifier.fillMaxWidth())
    }
}

@Composable
private fun LoadLine(refusal: String?, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        modifier = modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
    ) {
        if (refusal != null) {
            Icon(Icons.Outlined.ErrorOutline, contentDescription = null, Modifier.size(16.dp), colors.crimsonText)
            Text(refusal, style = style, color = colors.textPrimary)
        } else {
            CircularProgressIndicator(Modifier.size(16.dp), color = colors.textSecondary, strokeWidth = 2.dp)
            Text(stringResource(R.string.activity_loading_items), style = style, color = colors.textSecondary)
        }
    }
}

@Composable
private fun SongRow(
    card: FfiImportCard,
    song: FfiImportSong,
    state: LibraryImportsUiState,
    isWide: Boolean,
    margin: Dp,
    above: Dp,
    actions: LibraryImportActions,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val line = type.bodySm.inLinesOf(19.5.sp)
    var showsDetails by rememberSaveable(song.id) { mutableStateOf(false) }
    var showsMatches by rememberSaveable(song.id) { mutableStateOf(false) }
    val openDraft = state.drafts[song.id].takeIf { showsMatches }
    val isOpen = openDraft != null
    // While the picker is open, an answer to what was asked in it stands in it.
    val isInside = openDraft?.asked != null
    val seconds = secondsLeft(song.readyInMs?.let { state.cameAtMs + it.toLong() })
    val refusal = state.refusal(song)
    val isSent = song.sent != null
    val start = { action: FfiTransferAction ->
        when (action) {
            FfiTransferAction.TRY_AGAIN, FfiTransferAction.MATCH_AGAIN ->
                actions.import(card, song, FfiImportChoice.Auto)
            FfiTransferAction.CURRENT_TAGS -> actions.import(card, song, FfiImportChoice.AsIs)
            FfiTransferAction.CHOOSE_MATCH, FfiTransferAction.EDIT_TAGS -> {
                actions.findMatches(song)
                showsMatches = true
            }
            FfiTransferAction.DETAILS -> showsDetails = true
            FfiTransferAction.REMOVE_FROM_LIST -> actions.remove(card, song)
            // Only for downloads.
            FfiTransferAction.PICK_SOURCE, FfiTransferAction.STOP_DOWNLOADS, FfiTransferAction.DISCARD -> {}
        }
    }
    // While its matches show, the button is about them.
    val main = song.main?.let { if (isOpen) FfiTransferAction.CHOOSE_MATCH else it }
    val onlyShows = main == FfiTransferAction.DETAILS
    val button: (@Composable (Modifier) -> Unit)? = song.main?.let { action ->
        { width ->
            MainButton(
                action = action,
                title = song.title,
                isKept = true,
                isFinding = false,
                isOpen = isOpen,
                isImporting = song.sent == FfiImportSent.IMPORT,
                isRemoving = song.sent == FfiImportSent.REMOVE,
                // Hiding the matches changes nothing.
                isHeld = state.isHeld && !isOpen && !onlyShows,
                seconds = seconds.takeIf { !isOpen && action == FfiTransferAction.TRY_AGAIN },
                onClick = { if (isOpen) showsMatches = false else start(action) },
                modifier = width,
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
            if (isWide) button?.invoke(Modifier.widthIn(min = 200.dp))
            RowMenu(
                title = song.title,
                menu = song.menu.filter { it != main },
                isStopping = false,
                isImporting = song.sent == FfiImportSent.IMPORT,
                margin = margin,
                held = if (state.isHeld || isSent) song.menu - FfiTransferAction.DETAILS else emptyList(),
                onPick = start,
            )
        }
        if (!isWide && button != null) {
            Spacer(Modifier.size(14.dp))
            button(Modifier.fillMaxWidth())
        }
        if (refusal != null && !isInside) {
            // In a wide row it starts where the text does.
            TransferReason(refusal, Modifier.padding(start = if (isWide) 56.dp else 0.dp, top = 10.dp))
        }
    }
    if (openDraft != null) {
        MatchPicker(
            draft = openDraft,
            locks = PickerLocks(busy = isSent, heldBack = state.isHeld),
            isWide = isWide,
            // They come with the song.
            reload = null,
            refusal = refusal?.takeIf { isInside },
            actions = MatchPickerActions(
                edit = { actions.editMatches(song, it) },
                import = { actions.import(card, song, it) },
                loadAgain = {},
            ),
            modifier = Modifier.padding(horizontal = margin),
        )
    }
    if (showsDetails) {
        DetailsDialog(
            title = song.title,
            facts = listOf(
                R.string.downloads_label_result to listOfNotNull(stringResource(reasonText(song.reason)), song.said),
                R.string.downloads_label_file to listOf(song.sourcePath),
            ),
            output = song.output,
            onClose = { showsDetails = false },
        )
    }
}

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
            val isPaused = card.status == FfiImportStatus.PAUSED
            Buttons(
                first = stringResource(if (isPaused) R.string.activity_keep_paused else R.string.activity_keep_importing),
                second = stringResource(R.string.activity_cancel_remaining_confirm),
                style = type.body.copy(fontWeight = FontWeight.SemiBold),
            ) { isFirst, label, width ->
                if (isFirst) {
                    CloseButton(label, onClose, width.focusRequester(keep))
                    LaunchedEffect(Unit) { keep.requestFocusIfPresent() }
                } else {
                    SeriousButton(label, { if (canConfirm) onConfirm() }, width.heldBack(!canConfirm))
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

/** Where an import stands. While the connection is gone it can have moved on, unless it was over. */
@Composable
private fun statusText(card: FfiImportCard, isOffline: Boolean): String {
    val locale = LocalConfiguration.current.locales[0]
    val status = stringResource(
        when {
            isOffline && card.canCancel -> R.string.activity_last_update
            else -> when (card.status) {
                FfiImportStatus.QUEUED -> R.string.downloads_state_queued
                FfiImportStatus.RUNNING -> R.string.activity_status_running
                FfiImportStatus.PAUSED -> R.string.activity_status_paused
                FfiImportStatus.COMPLETED -> R.string.downloads_state_completed
                FfiImportStatus.CANCELLED -> R.string.downloads_state_cancelled
                FfiImportStatus.FAILED -> R.string.downloads_state_failed
            }
        },
    )
    val far = card.total?.let {
        stringResource(R.string.activity_batch_progress, status, number(card.done, locale), number(it, locale))
    } ?: status
    val started = card.started?.let(::localTime)?.let { day(it, locale) }
    return listOfNotNull(started, far).joinToString(" · ")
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
