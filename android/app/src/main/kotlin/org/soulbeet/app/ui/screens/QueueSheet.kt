package org.soulbeet.app.ui.screens

import android.os.SystemClock
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.QueueMusic
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.media3.common.Player
import kotlin.math.roundToInt
import kotlinx.coroutines.launch
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.elsewhere
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.ListMessage
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.components.fitsInto
import org.soulbeet.app.ui.components.rememberUndoRoom
import org.soulbeet.app.ui.components.requestFocusIfPresent

/** An index is the place in the queue itself. [onMove] alone counts in the order the songs play. */
class QueueActions(
    val onPlay: (index: Int) -> Unit = {},
    val onRemove: (index: Int) -> Unit = {},
    val onMove: (from: Int, to: Int) -> Unit = { _, _ -> },
    val onPromote: (index: Int) -> Unit = {},
    val onClearUpNext: () -> Unit = {},
    val onUndo: (key: String) -> Unit = {},
    val onOpenSave: () -> Unit = {},
    val onSave: (name: String) -> Unit = {},
    val onCloseSave: () -> Unit = {},
    val onSetEndless: (Boolean) -> Unit = {},
    val onSetEndlessFeel: (String) -> Unit = {},
    val onRefreshEndless: () -> Unit = {},
)

private val Margin = 16.dp
private val RowGap = 4.dp

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun QueueSheet(
    state: AppUiState,
    artAuthority: String,
    actions: QueueActions,
    onDismissNotice: () -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        sheetMaxWidth = Dp.Unspecified,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(state.notice, onDismissNotice)
        PlayerSheetSystemBars()
        val screen = LocalConfiguration.current
        val height = remember(screen.screenWidthDp, screen.screenHeightDp) { SheetHeight() }
        QueueContent(
            state = state,
            artAuthority = artAuthority,
            actions = actions,
            modifier = Modifier
                .navigationBarsPadding()
                .displayCutoutPadding()
                .keepsHeight(height, least = screen.screenHeightDp.dp * 0.6f, isKnown = !canLoad(state)),
        )
    }
    state.saveQueue?.let { SaveQueueDialog(it, onSave = actions.onSave, onClose = actions.onCloseSave) }
}

private class SheetHeight(var pixels: Int = 0)

/**
 * The sheet stands on its lower edge, so everything in it would move with every song that comes or
 * goes. It keeps the height it opens with, and [least] leaves room for songs that come later.
 */
private fun Modifier.keepsHeight(height: SheetHeight, least: Dp, isKnown: Boolean): Modifier =
    layout { measurable, constraints ->
        val free = constraints.copy(minHeight = least.roundToPx().coerceIn(constraints.minHeight, constraints.maxHeight))
        val kept = height.pixels.coerceAtMost(constraints.maxHeight)
        val content = measurable.measure(if (kept == 0) free else constraints.copy(minHeight = kept, maxHeight = kept))
        if (kept == 0 && isKnown) height.pixels = content.height
        layout(content.width, content.height) { content.place(0, 0) }
    }

@Composable
internal fun QueueContent(
    state: AppUiState,
    artAuthority: String,
    actions: QueueActions,
    modifier: Modifier = Modifier,
) {
    val entries = state.effectiveQueueEntries
    val playingAt = state.effectiveActiveDisplayIndex
    val sections = remember(entries, playingAt) { queueSections(entries, playingAt) }
    val device = state.elsewhere?.name.takeIf { state.isRemoteControlling }
    val canEdit = entries.isNotEmpty() && !state.isRemoteControlling
    var editing by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(canEdit) { if (!canEdit) editing = false }

    val byKeyboard = LocalInputModeManager.current.inputMode == InputMode.Keyboard
    val focus = remember { QueueFocus() }
    LaunchedEffect(sections.places) { focus.follow(sections) }
    val rests = remember { QueueRests(SystemClock::elapsedRealtime) }
    SideEffect { rests.follow(playingAt, entries.size) }
    val undoRoom = rememberUndoRoom(least = 88.dp)

    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
        if (entries.isEmpty()) {
            EmptyQueue(device, isLoading = canLoad(state), modifier = Modifier.align(Alignment.Center))
        } else {
            Column(Modifier.takesPresses(rests::takesPress)) {
                QueueToolbar(
                    count = entries.size,
                    device = device,
                    editing = editing,
                    canClear = sections.upNext.isNotEmpty() || sections.endless.isNotEmpty(),
                    onSave = actions.onOpenSave,
                    onClear = {
                        if (byKeyboard) focus.afterClear(sections)
                        actions.onClearUpNext()
                    },
                    onEdit = { editing = !editing },
                    editFocus = focus.edit,
                    modifier = Modifier.padding(start = Margin, end = Margin, bottom = 8.dp),
                )
                QueueList(
                    state = state,
                    artAuthority = artAuthority,
                    sections = sections,
                    editing = editing && canEdit,
                    actions = actions,
                    focus = focus,
                    byKeyboard = byKeyboard,
                    onRemove = { row ->
                        if (byKeyboard) focus.afterRemoval(sections, row)
                        actions.onRemove(row.entry.index)
                    },
                    rests = rests,
                    end = undoRoom.height,
                )
            }
        }
        UndoNoticeBar(
            undoNotice = state.undoNotice,
            onUndo = { key ->
                if (byKeyboard) focus.afterUndo(sections)
                actions.onUndo(key)
            },
            modifier = Modifier.align(Alignment.BottomCenter).fitsInto(undoRoom).padding(Margin),
        )
    }
}

/** While [ready] says no, a press reaches nothing in here. */
private fun Modifier.takesPresses(ready: () -> Boolean): Modifier = pointerInput(Unit) {
    awaitEachGesture {
        val press = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
        if (!ready()) press.consume()
    }
}

private fun canLoad(state: AppUiState) = !state.isRemoteControlling && state.isLoadingQueue

/** Where the keyboard goes when a row it was on is gone or moved, or when Undo brings rows back. */
private class QueueFocus {
    private enum class On { Row, Handle, Minus }

    /** [find] gets the queue as it is afterwards. Without a row in sight Edit or Done takes the focus. */
    private class Waiting(val places: List<List<String>>, val on: On, val find: (QueueSections) -> String?)

    private var waiting: Waiting? = null
    private var key by mutableStateOf<String?>(null)
    private var on by mutableStateOf(On.Row)
    private val requester = FocusRequester()
    val edit = FocusRequester()

    /** To the next row of the same part, and never to the minus of the playing song by itself. */
    fun afterRemoval(sections: QueueSections, row: QueueRow) {
        val part = sections.parts.indexOfFirst { row in it }
        val at = sections.parts.getOrNull(part)?.indexOf(row) ?: 0
        waiting = Waiting(sections.places, On.Minus) { now ->
            now.parts.getOrNull(part)?.let { it.getOrNull(at) ?: it.lastOrNull() }?.key
        }
    }

    fun afterClear(sections: QueueSections) {
        waiting = Waiting(sections.places, On.Row) { null }
    }

    fun afterUndo(sections: QueueSections) {
        val before = sections.order.toSet()
        waiting = Waiting(sections.places, On.Row) { now -> now.order.firstOrNull { it !in before } }
    }

    fun afterPromotion(sections: QueueSections, row: QueueRow) {
        waiting = Waiting(sections.places, On.Handle) { row.key }
    }

    /** In another part its row is a new one, which has never had the focus. */
    suspend fun afterMoves(row: QueueRow) = focus(row.key, On.Handle)

    suspend fun follow(sections: QueueSections) {
        val before = waiting?.takeIf { it.places != sections.places } ?: return
        waiting = null
        focus(before.find(sections), before.on)
    }

    private suspend fun focus(key: String?, on: On) {
        this.on = on
        this.key = key
        withFrameNanos {}
        // The row may be one the list has scrolled past.
        if (key == null || !requester.requestFocusIfPresent()) edit.requestFocusIfPresent()
    }

    fun onRow(row: QueueRow) = on(row, On.Row)

    fun onHandleOf(row: QueueRow) = on(row, On.Handle)

    fun onMinusOf(row: QueueRow) = on(row, On.Minus)

    private fun on(row: QueueRow, on: On) =
        if (key == row.key && this.on == on) Modifier.focusRequester(requester) else Modifier
}

@Composable
private fun EmptyQueue(device: String?, isLoading: Boolean, modifier: Modifier) {
    ListMessage(
        icon = Icons.AutoMirrored.Filled.QueueMusic,
        title = when {
            isLoading -> stringResource(R.string.android_queue_loading)
            device != null -> stringResource(R.string.player_queue_empty_remote_title, device)
            else -> stringResource(R.string.player_queue_empty_title)
        },
        line = when {
            isLoading -> null
            device != null -> stringResource(R.string.player_queue_empty_remote_hint, device)
            else -> stringResource(R.string.player_queue_empty_hint)
        },
        busy = isLoading,
        modifier = modifier,
    )
}

private const val PLAYING = "playing"
private const val UP_NEXT = "up_next"
private const val ENDLESS = "endless"
private const val EARLIER = "earlier"

private fun QueueSections.layoutOrder(): List<String> = buildList {
    if (playing != null) add(PLAYING)
    if (upNext.isNotEmpty()) add(UP_NEXT)
    upNext.mapTo(this) { it.key }
    add(ENDLESS)
    endless.mapTo(this) { it.key }
    if (earlier.isNotEmpty()) add(EARLIER)
    earlier.mapTo(this) { it.key }
}

@Composable
private fun QueueList(
    state: AppUiState,
    artAuthority: String,
    sections: QueueSections,
    editing: Boolean,
    actions: QueueActions,
    focus: QueueFocus,
    byKeyboard: Boolean,
    onRemove: (QueueRow) -> Unit,
    rests: QueueRests,
    end: Dp,
) {
    val colors = LocalSoulbeetColors.current
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val remote = state.isRemoteControlling
    val canRemove = editing || remote
    val order = sections.order
    val layoutOrder = remember(sections) { sections.layoutOrder() }
    val list = rememberLazyListState()
    val drag = remember { QueueDragState(list, sections) }
    drag.sections = sections
    LaunchedEffect(order) { drag.cancelIfStale() }
    val edge = with(LocalDensity.current) { 32.dp.toPx() }
    LaunchedEffect(drag.row) { drag.scrollAtEdges(edge) }

    var asked by rememberSaveable(stateSaver = AskedSong.Saver) { mutableStateOf<AskedSong?>(null) }
    var spoken by remember { mutableStateOf("") }
    val placeWords = stringResource(R.string.player_song_place)

    // A list follows its first row. After a move it stays where it is.
    var movedFrom by remember { mutableStateOf<List<String>?>(null) }
    SideEffect {
        if (movedFrom.let { it != null && it != order }) {
            movedFrom = null
            list.requestScrollToItem(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset)
        }
    }
    val move = { row: QueueRow, to: Int ->
        movedFrom = order
        actions.onMove(row.at, to)
    }

    @Composable
    fun LazyItemScope.placed(key: String): Modifier = Modifier
        .animateItem(
            fadeInSpec = tween(150),
            placementSpec = if (drag.row == null) spring(visibilityThreshold = IntOffset.VisibilityThreshold) else null,
            fadeOutSpec = tween(120),
        )
        .givesWay(drag, key, layoutOrder)
        .padding(horizontal = Margin)

    fun isOffline(row: QueueRow) = !remote && row.entry.track.id in state.offlineTrackIds

    val song: @Composable LazyItemScope.(QueueRow) -> Unit = { row ->
        QueueSongRow(
            row = row,
            showHandle = editing && sections.moveRange(row) != null,
            canRemove = canRemove,
            isOffline = isOffline(row),
            modifier = placed(row.key)
                .alpha(if (drag.row?.key == row.key) 0f else 1f)
                .padding(bottom = RowGap),
            onPlay = { actions.onPlay(row.entry.index) },
            onHandle = { asked = AskedSong(row.entry.track.id, row.at, fromEndless = row in sections.endless) },
            onRemove = { if (rests.takesMinus()) onRemove(row) },
            body = focus.onRow(row),
            handle = focus.onHandleOf(row).dragHandle(
                onTake = {
                    drag.take(row).also { if (it) haptics.performHapticFeedback(HapticFeedbackType.LongPress) }
                },
                onDrag = drag::dragBy,
                onDrop = {
                    scope.launch {
                        drag.drop { dropped, to ->
                            move(dropped, to)
                            spoken = placeWords.format(dropped.entry.track.title, to + 1, order.size)
                        }
                    }
                },
                onCancel = drag::cancel,
            ),
            remove = focus.onMinusOf(row),
        )
    }

    Box(Modifier.clipToBounds()) {
        LazyColumn(Modifier.fillMaxWidth(), state = list, contentPadding = PaddingValues(bottom = end)) {
            sections.playing?.let { row ->
                item(key = PLAYING) {
                    PlayingCard(
                        row = row,
                        artAuthority = artAuthority,
                        isPlaying = state.effectivePlayback.isPlaying,
                        canRemove = canRemove,
                        onPlay = { actions.onPlay(row.entry.index) },
                        onRemove = { if (rests.takesMinus()) onRemove(row) },
                        modifier = Modifier.padding(horizontal = Margin),
                        body = focus.onRow(row),
                    )
                }
            }
            if (sections.upNext.isNotEmpty()) {
                item(key = UP_NEXT) {
                    Row(
                        modifier = Modifier.padding(start = Margin, end = Margin, top = 24.dp, bottom = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Heading(stringResource(R.string.player_up_next), Modifier.weight(1f))
                        if (state.effectiveShuffleEnabled) {
                            Icon(
                                imageVector = Icons.Filled.Shuffle,
                                contentDescription = stringResource(R.string.player_shuffle),
                                tint = colors.leafText,
                                modifier = Modifier.size(16.dp),
                            )
                        }
                    }
                }
                items(sections.upNext, key = { it.key }) { song(it) }
            }
            item(key = ENDLESS) {
                EndlessPart(
                    enabled = state.effectiveEndlessEnabled,
                    feel = state.playback.endlessFeel,
                    isFinding = !remote && state.playback.endlessLoading,
                    isPaused = state.effectiveEndlessEnabled && state.effectiveRepeatMode != Player.REPEAT_MODE_OFF,
                    isRemote = remote,
                    actions = actions,
                    onSwitch = { if (rests.takesSwitch()) actions.onSetEndless(it) },
                    modifier = placed(ENDLESS).padding(top = if (sections.upNext.isEmpty()) 12.dp else 12.dp - RowGap),
                )
            }
            items(sections.endless, key = { it.key }) { song(it) }
            if (sections.earlier.isNotEmpty()) {
                item(key = EARLIER) {
                    val above = if (sections.endless.isEmpty()) 24.dp else 24.dp - RowGap
                    Heading(stringResource(R.string.player_earlier), placed(EARLIER).padding(top = above, bottom = 8.dp))
                }
                items(sections.earlier, key = { it.key }) { song(it) }
            }
        }
        drag.row?.let { row ->
            QueueSongRow(
                row = row,
                showHandle = true,
                canRemove = true,
                isOffline = isOffline(row),
                modifier = Modifier
                    .offset { IntOffset(0, drag.top.roundToInt()) }
                    .padding(start = Margin, end = Margin, bottom = RowGap)
                    .shadow(8.dp, SoulbeetShapes.sm)
                    .background(colors.surfaceHighest)
                    .clearAndSetSemantics {},
            )
        }
        Spoken(spoken)
    }

    val movingRow = asked?.rowIn(sections)
    LaunchedEffect(movingRow == null) { if (movingRow == null) asked = null }
    if (movingRow != null) {
        MoveSongDialog(
            row = movingRow,
            range = sections.moveRange(movingRow),
            isEndless = movingRow in sections.endless,
            wasEndless = asked?.fromEndless == true,
            count = order.size,
            onMove = { to ->
                asked = asked?.movedTo(movingRow.at, to)
                move(movingRow, to)
            },
            onPromote = {
                asked = null
                rests.afterDialog()
                if (byKeyboard) focus.afterPromotion(sections, movingRow)
                actions.onPromote(movingRow.entry.index)
            },
            onRemove = {
                asked = null
                rests.afterDialog()
                onRemove(movingRow)
            },
            onClose = {
                asked = null
                if (byKeyboard) scope.launch { focus.afterMoves(movingRow) }
            },
        )
    }
}

@Composable
private fun Heading(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = LocalSoulbeetTypography.current.body.copy(lineHeight = 20.sp, fontWeight = FontWeight.SemiBold),
        color = LocalSoulbeetColors.current.textPrimary,
        modifier = modifier.semantics { heading() },
    )
}
