package org.soulbeet.app.ui.screens

import androidx.activity.compose.BackHandler
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.runtime.MutableIntState
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalInputModeManager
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
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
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
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.Menu
import org.soulbeet.app.ui.components.MenuChoice
import org.soulbeet.app.ui.components.MenuDivider
import org.soulbeet.app.ui.components.MenuTitle
import org.soulbeet.app.ui.components.NoticeButton
import org.soulbeet.app.ui.components.NoticeCard
import org.soulbeet.app.ui.components.SpokenEnd
import org.soulbeet.app.ui.components.letsGoOfFocus
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickLeftOut
import org.soulbeet.core.FfiPickMissing
import org.soulbeet.core.FfiPickNoAnswer
import org.soulbeet.core.FfiPickSort
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.SourcePickHandleInterface
import kotlinx.coroutines.launch
import kotlin.math.ceil

/** From the page to the edges of the sheet. */
internal val PageSide = 20.dp

/** With text of the usual size. In a lower window the sheet needs almost all of it. */
private const val LowWindow = 480

/** The sources a search found, the songs to take from them, and one bar that sends them. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun DownloadOptionsSheet(
    shown: SourcePickUi,
    /** The list of transfers is old, so nothing is asked of the server. */
    isHeld: Boolean,
    offlineOnly: Boolean,
    onViewTransfers: () -> Unit,
    onDismiss: () -> Unit,
    notice: UiNotice? = null,
    onDismissNotice: () -> Unit = {},
    isAdmin: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val isLow = LocalConfiguration.current.run { screenHeightDp < LowWindow * fontScale }
    val held = whyHeld(isHeld, offlineOnly)
    val details = rememberSaveable(shown.of.key) { mutableStateOf<String?>(null) }
    val frame = PickFrame(
        above = if (isLow) 16.dp else 56.dp,
        modifier = Modifier.windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal)),
        buttons = Modifier.navigationBarsPadding(),
        isAdmin = isAdmin,
    )
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        key(shown.of.key) { PickPage(shown, frame, held, onViewTransfers, onDismiss, details) }
    }
}

/** Why nothing can be searched for or sent now. */
@StringRes
internal fun whyHeld(isHeld: Boolean, offlineOnly: Boolean): Int? = when {
    offlineOnly -> R.string.modal_offline_refused
    isHeld -> R.string.search_held_no_connection
    else -> null
}

/** What differs between the sheet of Download options and the Sources view of Search. */
internal class PickFrame(
    /** Null where the page is one with what stands above it. */
    @StringRes val title: Int? = R.string.search_download_options,
    /** From the page to its edges. */
    val side: Dp = PageSide,
    /** What stays in sight above a sheet. */
    val above: Dp = 0.dp,
    /** How far the player and the tabs stand in front of the page. The bar ends above them. */
    val pageEnd: Dp = 0.dp,
    val modifier: Modifier = Modifier,
    /** For the buttons of the bar. */
    val buttons: Modifier = Modifier,
    /** The listener is in a field above the page, which keeps the focus. */
    val isTyping: () -> Boolean = { false },
    /** Nothing else is open in front of it. */
    val takesBack: Boolean = true,
    /** Below the title, and part of the head. Gets the filters with the room there is for them. */
    val controls: (@Composable (filters: @Composable (Dp) -> Unit) -> Unit)? = null,
    /** Stands where the sources would, before anything was searched for. */
    val idle: @Composable () -> Unit = {},
    /** Told how high the bar is, for what stands above it. */
    val onBarHeight: (Dp) -> Unit = {},
    /** The listener can switch services on. */
    val isAdmin: Boolean = false,
)

@Composable
internal fun PickPage(
    /** Null before anything was searched for. */
    shown: SourcePickUi?,
    frame: PickFrame,
    /** Why nothing can be searched for or sent now. */
    @StringRes held: Int?,
    onViewTransfers: () -> Unit,
    onDismiss: () -> Unit,
    /** The key of the source whose technical side is shown. */
    details: MutableState<String?> = rememberSaveable(shown?.of?.key) { mutableStateOf(null) },
) {
    val key = shown?.of?.key
    val now = shown?.view
    val isOther = now?.otherSource != null
    val hasReason = shown?.of?.reason != null && !isOther
    var unavailableOpen by rememberSaveable(key) { mutableStateOf(false) }
    val hasUnavailable = now != null && !isOther && unavailableOpen && !now.searching && now.unavailable.isNotEmpty()
    // The song that opened the choice of another source.
    var opener by remember(key) { mutableStateOf<String?>(null) }
    val leaveOther = { opener = shown?.pick?.leaveOtherSource() }
    BackHandler(enabled = isOther && frame.takesBack, onBack = leaveOther)
    val sources = rememberSourceList()
    val otherSources = key(isOther) { rememberSourceList() }
    val list = if (isOther) otherSources else sources

    val title = remember { FocusRequester() }
    val result = remember { FocusRequester() }
    var returnTo by remember(key) { mutableStateOf<String?>(null) }
    val isSending = now?.sending == true
    var was by remember(key) { mutableStateOf(isOther to isSending) }
    // The one place that moves the focus. An answer can leave the other source as well, and comes first.
    LaunchedEffect(key, isOther, isSending) {
        val (wasOther, wasSending) = was
        was = isOther to isSending
        returnTo = null
        val isAnswered = wasSending && !isSending && now?.bar is FfiPickBar.Result
        val nth = now?.cards.orEmpty().indexOfFirst { card -> card.open && card.songs.any { it.key == opener } }
        when {
            isAnswered -> result.requestFocusIfPresent()
            isOther == wasOther -> {}
            isOther -> title.requestFocusIfPresent()
            nth < 0 -> {
                if (sources.headRoom.intValue > 0) sources.state.scrollToItem(0)
                title.requestFocusIfPresent()
            }
            else -> {
                val at = listOf(true, hasReason, true, hasUnavailable).count { it } + nth
                val inSight = sources.state.layoutInfo.visibleItemsInfo
                if (inSight.none { it.index == at }) sources.state.scrollToItem(at)
                returnTo = opener
            }
        }
    }

    val count = remember { FocusRequester() }
    val cardTitle = remember { FocusRequester() }
    var isFocused by remember { mutableStateOf(false) }
    var askedAgain by remember(key) { mutableStateOf<AskedAgain?>(null) }
    val input = LocalInputModeManager.current
    val letGo = letsGoOfFocus()
    val tryAgain = { service: String? ->
        if (shown != null) {
            letGo()
            askedAgain = AskedAgain(service, shown.view)
            if (service == null) shown.pick.searchAgain() else shown.pick.askAgain(service)
        }
    }
    LaunchedEffect(now) {
        val asked = askedAgain ?: return@LaunchedEffect
        if (now == null || now == asked.before) return@LaunchedEffect
        val isThere = when (val service = asked.service) {
            null -> now.noAnswer != null && asked.before.noAnswer != null || now.nothingFound && asked.before.nothingFound
            else -> hasUnavailable && now.unavailable.any { it.id == service }
        }
        // What the listener went to after the press keeps the focus. With keys the system gives it to
        // the first button of the page when the pressed one goes away, and nobody chose that.
        if (!isThere) {
            withFrameNanos {}
            val place = when {
                isOther -> title
                now.noAnswer != null || now.nothingFound -> cardTitle
                else -> count
            }
            val isChosen = frame.isTyping() || isFocused && (asked.hasMoved || input.inputMode == InputMode.Touch)
            if (!isChosen) place.requestFocusIfPresent()
            asked.hasMoved = true
        }
        if (!now.searching) askedAgain = null
    }

    val isPage = frame.controls != null
    var asked by rememberSaveable { mutableStateOf(key) }
    LaunchedEffect(key) {
        if (key == asked) return@LaunchedEffect
        asked = key
        if (key == null || !isPage) return@LaunchedEffect
        withFrameNanos {}
        sources.show(1)
    }

    // The first focus is given by the window, as after the phone is turned, so it moves nothing.
    var hasFocus by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val hasBar = now != null && (isOther || !now.nothingFound && now.noAnswer == null)
    val onBack = if (isOther) leaveOther else onDismiss
    PageLayout(
        frame,
        Modifier
            .onFocusChanged { on ->
                isFocused = on.hasFocus
                scope.launch { hasFocus = on.hasFocus }
            }
            .focusGroup(),
        scrollsHead = isPage && !isOther,
        list = list,
        head = { Head(now, shown?.pick, title, frame, onBack, onFocus = { if (hasFocus) list.showHead() }) },
        words = { if (now != null && hasBar) BarWords(now, held, result) },
        buttons = {
            if (shown != null && hasBar) {
                BarButtons(
                    view = shown.view,
                    pick = shown.pick,
                    isHeld = held != null,
                    onCancel = leaveOther,
                    onViewTransfers = onViewTransfers,
                )
            }
        },
    ) {
        LazyColumn(
            state = list.state,
            contentPadding = PaddingValues(
                start = frame.side,
                end = frame.side,
                bottom = if (hasBar) 16.dp else 16.dp + frame.pageEnd,
            ),
            modifier = Modifier.fillMaxSize(),
        ) {
            item(key = "head") {
                Spacer(Modifier.layout { _, constraints -> layout(constraints.maxWidth, list.headRoom.intValue) {} })
            }
            if (shown == null) {
                item(key = "idle") { frame.idle() }
                return@LazyColumn
            }
            val (of, view, pick) = shown
            if (hasReason) {
                item(key = "reason") { Note(manualReason(of.reason!!), Modifier.padding(top = 4.dp)) }
            }
            item(key = "sources") {
                // Below a head that scrolls no source may be in sight, so the keyboard enters the list here.
                when (val missing = view.otherSource) {
                    // The card says it when nobody answered.
                    null -> if (view.noAnswer == null) {
                        SourcesLine(view, unavailableOpen, isPage, count, onToggle = { unavailableOpen = !unavailableOpen })
                    }
                    else -> {
                        val entry = if (list.headRoom.intValue == 0) Modifier else {
                            Modifier.focusable().semantics(mergeDescendants = true) {}
                        }
                        ForSongs(missing, entry)
                    }
                }
            }
            if (hasUnavailable) {
                item(key = "unavailable") {
                    Unavailable(view, held == null, Modifier.padding(bottom = 16.dp), onAsk = tryAgain)
                }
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
                        returnTo = returnTo,
                        onReturned = { returnTo = null },
                        onDetails = { details.value = card.key },
                    )
                }
            }
            val noAnswer = view.noAnswer
            if (noAnswer != null) {
                item(key = "missed") { NobodyAnswered(view, noAnswer, held, frame.isAdmin, cardTitle, onSearch = { tryAgain(null) }) }
            } else if (view.nothingFound) {
                item(key = "nothing") { NothingFound(view, held, cardTitle, onSearch = { tryAgain(null) }) }
            }
            // Below the sources, so that none of them moves when a search ends.
            if (isOther && noAnswer == null && (view.searching || view.unavailable.isNotEmpty())) {
                item(key = "still") {
                    val above = Modifier.padding(top = if (view.cards.isEmpty() && !view.nothingFound) 0.dp else 12.dp)
                    if (view.searching) Searching(above) else Unavailable(view, held == null, above, tryAgain)
                }
            }
            if (view.earlier.isNotEmpty()) {
                item(key = "earlier") {
                    val above = if (view.nothingFound || noAnswer != null) 20.dp else 0.dp
                    Note(
                        stringResource(R.string.android_search_previous_matches),
                        Modifier.padding(top = above, bottom = 12.dp),
                    )
                }
                items(view.earlier, key = { "earlier ${it.key}" }) { card ->
                    EarlierCard(card, Modifier.padding(top = if (card == view.earlier.first()) 0.dp else 12.dp))
                }
            }
            if (view.leftOut == FfiPickLeftOut.LOSSY && !view.searching && noAnswer == null && (isOther || !view.nothingFound)) {
                item(key = "hidden") {
                    Note(stringResource(R.string.search_lossy_hidden_note), Modifier.padding(top = 12.dp))
                }
            }
            if (!isOther && !view.searching && !view.nothingFound && noAnswer == null) {
                item(key = "again") { SearchAgain(held == null && !view.sending, onClick = { tryAgain(null) }) }
            }
        }
    }
    now?.cards?.find { it.key == details.value }?.let { SourceDetailsDialog(it, onClose = { details.value = null }) }
}

/** A press on Try again, whose button may be gone with the answer. */
private class AskedAgain(
    /** Null asks all of them. */
    val service: String?,
    val before: FfiPickView,
) {
    var hasMoved = false
}

/** The sources and the room they leave for a head that scrolls with them. */
private class SourceList(val state: LazyListState, val headRoom: MutableIntState) {
    /** The list begins lower down without the [room], and the sources stay where they are on the screen. */
    fun leaveRoom(room: Int) {
        val change = room - headRoom.intValue
        if (change == 0) return
        headRoom.intValue = room
        // Below the first item, which is the room, the place in the list has to change with it.
        val first = state.firstVisibleItemIndex
        if (first > 0) state.requestScrollToItem(first, state.firstVisibleItemScrollOffset - change)
    }

    /** Moves no further than it takes to have the item at [index] whole in sight. */
    suspend fun show(index: Int) {
        // It is as high as its words, which are not known before it is there.
        repeat(2) {
            val info = state.layoutInfo
            val end = info.viewportEndOffset - info.afterContentPadding
            val item = info.visibleItemsInfo.find { it.index == index }
            if (item != null && item.offset + item.size <= end) return
            state.scrollToItem(index, (item?.size ?: 0) - end)
        }
    }

    /** Where the head stands. Out of sight it is right above the page, where the keyboard still finds it. */
    fun headTop(): Int = when {
        headRoom.intValue == 0 -> 0
        state.firstVisibleItemIndex == 0 -> -state.firstVisibleItemScrollOffset
        else -> -headRoom.intValue
    }

    fun showHead() {
        if (headTop() != 0) state.requestScrollToItem(0)
    }
}

@Composable
private fun rememberSourceList(): SourceList {
    val state = rememberLazyListState()
    val headRoom = rememberSaveable { mutableIntStateOf(0) }
    return remember(state, headRoom) { SourceList(state, headRoom) }
}

/**
 * The bar stands at the lower edge, whatever the page says. The head stands still while two songs
 * fit below it, else it scrolls with the [sources], as one that [scrollsHead] always does. Where a
 * window is too low for its text, [words] scroll too, so that all [buttons] and one and a half songs
 * stay in sight.
 */
@Composable
private fun PageLayout(
    frame: PickFrame,
    modifier: Modifier,
    scrollsHead: Boolean,
    list: SourceList,
    head: @Composable () -> Unit,
    words: @Composable ColumnScope.() -> Unit,
    buttons: @Composable () -> Unit,
    sources: @Composable () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val scroll = rememberScrollState()
    val parts = listOf<@Composable () -> Unit>(
        { Box { head() } },
        { Box { sources() } },
        {
            Surface(color = colors.surfaceHigh) {
                Box(contentAlignment = Alignment.TopCenter) { HorizontalDivider(color = colors.borderDefault) }
            }
        },
        { Column(Modifier.verticalScroll(scroll).padding(horizontal = frame.side), content = words) },
        { Box(frame.buttons.padding(horizontal = frame.side)) { buttons() } },
    )
    // What is scrolled away does not show above the page.
    val clipped = Modifier.graphicsLayer { clip = list.headTop() != 0 }
    Layout(parts, modifier.then(frame.modifier).then(clipped)) { (heads, lists, grounds, said, actions), constraints ->
        val width = constraints.maxWidth
        val gap = 12.dp.roundToPx()
        val full = (constraints.maxHeight - frame.above.roundToPx()).coerceAtLeast(0)
        val loose = constraints.copy(minWidth = width, minHeight = 0, maxHeight = full)
        val top = heads.first().measure(loose)
        // The name of a song, and its state on two lines.
        val song = gap + lineOf(14, 19f) + lineOf(13, 18f) * 2
        val button = actions.first().measure(loose)
        val hasButton = button.height > 0
        // Without a bar the sources go on behind what is in front of the page.
        val height = if (hasButton) (full - frame.pageEnd.roundToPx()).coerceAtLeast(0) else full
        val natural = said.first().maxIntrinsicHeight(width)
        val gaps = if (!hasButton) 0 else if (natural > 0) gap * 3 else gap * 2
        val room = height - button.height - gaps
        val leastWords = minOf(natural, lineOf(17, 22f) * 3 / 2)
        val isStill = !scrollsHead && room - top.height - leastWords >= song * 2
        val songs = if (isStill) top.height + song * 2 else (song * 1.55f).toInt()
        val text = said.first().measure(
            Constraints.fixed(width, (room - songs).coerceIn(leastWords, maxOf(natural, leastWords))),
        )
        val barTop = (room - text.height).coerceAtLeast(0)
        list.leaveRoom(if (isStill) 0 else top.height)
        val listTop = if (isStill) top.height else 0
        val listed = lists.first().measure(Constraints.fixed(width, (barTop - listTop).coerceAtLeast(0)))
        val ground = grounds.first().measure(Constraints.fixed(width, (full - barTop).coerceAtLeast(0)))
        frame.onBarHeight(if (hasButton) (height - barTop).toDp() else 0.dp)
        layout(width, full) {
            // It comes first for the keyboard, and lies over the room in the list.
            top.place(0, list.headTop(), zIndex = 1f)
            listed.place(0, listTop)
            if (hasButton) ground.place(0, barTop)
            text.place(0, barTop + gap)
            button.place(0, height - gap - button.height)
        }
    }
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
private fun Head(
    view: FfiPickView?,
    pick: SourcePickHandleInterface?,
    focus: FocusRequester,
    frame: PickFrame,
    onBack: () -> Unit,
    /** Something in it was reached, which may be out of sight. */
    onFocus: () -> Unit,
) {
    val isOther = view?.otherSource != null
    val seen = Modifier.onFocusChanged { if (it.hasFocus) onFocus() }
    val title = if (isOther) R.string.search_choose_other_source else frame.title
    // They are for the sources of the page, not for those of a missing song.
    val hasFilters = view != null && !isOther && (view.cards.isNotEmpty() || view.activeFilters > 0u)
    val filters: @Composable (Dp) -> Unit = { room ->
        if (view != null && pick != null && hasFilters) Filters(view, pick, room, seen)
    }
    Column {
        if (title != null) TitleRow(stringResource(title), focus, frame.side, onBack, seen, filters)
        // They are for the search of the page, not for that of a missing song.
        if (!isOther) frame.controls?.let { controls -> Box(seen) { controls(filters) } }
    }
}

/** [end] gets the room beside the title. */
@Composable
private fun TitleRow(
    title: String,
    focus: FocusRequester,
    side: Dp,
    onBack: () -> Unit,
    /** Tells of the focus. */
    seen: Modifier,
    end: @Composable (Dp) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    // A name with a hyphen breaks there, and not inside a word.
    val style = pickText(20, 24f, FontWeight.Bold).copy(letterSpacing = (-0.015).em, hyphens = Hyphens.Auto)
    Box(Modifier.fillMaxWidth()) {
        IconButton(onClick = onBack, modifier = seen.offset(x = side - 16.67.dp).size(48.dp)) {
            Icon(
                imageVector = Icons.AutoMirrored.Outlined.ArrowBack,
                contentDescription = stringResource(R.string.modal_back),
                tint = colors.textPrimary,
                modifier = Modifier.size(22.dp),
            )
        }
        BoxWithConstraints(Modifier.padding(start = side + 26.dp, end = side)) {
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
                        .focusRequester(focus)
                        .then(seen)
                        .focusable()
                        .semantics { heading() },
                )
                end(room - measured(title, style) - 8.dp)
            }
        }
    }
}

/** How high a line of [pickText] is. A large font grows less than its sizes say, and its lines with it. */
private fun Density.lineOf(size: Int, line: Float): Int = ceil(size.sp.toPx() * line / size).toInt()

@Composable
internal fun measured(text: String, style: TextStyle): Dp {
    val width = rememberTextMeasurer().measure(text, style, softWrap = false).size.width
    return with(LocalDensity.current) { width.toDp() }
}

/** Only its icon stays when the words do not fit into [room]. */
@Composable
private fun Filters(view: FfiPickView, pick: SourcePickHandleInterface, room: Dp, modifier: Modifier) {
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
            modifier = modifier.semantics {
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
        if (open) {
            Menu(title = label, subtitle = null, fromEnd = 0.dp, onClose = { open = false }) { FilterEntries(view, pick) }
        }
    }
}

@Composable
private fun FilterEntries(view: FfiPickView, pick: SourcePickHandleInterface) {
    MenuTitle(stringResource(R.string.search_sort_label))
    for (sort in FfiPickSort.entries) {
        MenuChoice(stringResource(sortName(sort)), isChosen = view.sort == sort, onClick = { pick.setSort(sort) })
    }
    MenuDivider()
    MenuTitle(stringResource(R.string.downloads_label_source))
    MenuChoice(stringResource(R.string.search_filter_all), isChosen = view.service == null, onClick = { pick.setService(null) })
    for (service in view.services) {
        MenuChoice(
            label = service.name,
            isChosen = view.service == service.id,
            onClick = { pick.setService(service.id) },
            detail = service.sources.toString(),
        )
    }
}

/** The line under the title. */
private val Line = Modifier
    .fillMaxWidth()
    .heightIn(min = 48.dp)
    .padding(vertical = 8.dp)

/** The songs another source is looked for. */
@Composable
private fun ForSongs(missing: FfiPickMissing, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    Box(modifier.then(Line), contentAlignment = Alignment.CenterStart) {
        Text(
            text = forSongs(missing, SpanStyle(colors.textPrimary, fontWeight = FontWeight.SemiBold)),
            style = pickText(14, 20f),
            color = colors.textSecondary,
        )
    }
}

@Composable
private fun Searching(modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        modifier = modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
    ) {
        CircularProgressIndicator(Modifier.size(16.dp), colors.textSecondary, strokeWidth = 2.dp)
        Text(stringResource(R.string.search_searching_sources), style = pickText(13, 20f), color = colors.textSecondary)
    }
}

/** The same on a page, with one distance to the sources for one and for two lines of text. */
private val PageLine = Modifier
    .fillMaxWidth()
    .heightIn(min = 48.dp)
    .padding(top = 8.dp, bottom = 12.dp)

/**
 * How many sources there are. It is as high as its longest words from the start, so that the sources
 * do not move when the search ends.
 */
@Composable
private fun SourcesLine(view: FfiPickView, isOpen: Boolean, isPage: Boolean, focus: FocusRequester, onToggle: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val style = pickText(13, 20f)
    val canOpen = view.unavailable.isNotEmpty() && !view.searching
    val takesFocus = Modifier.focusRequester(focus).focusable()
    // While a finger is used, a button takes no focus by itself.
    val isTouched = LocalInputModeManager.current.inputMode == InputMode.Touch
    val toggle = if (!canOpen) Modifier else {
        Modifier
            .then(if (isTouched) takesFocus else Modifier.focusRequester(focus))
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
    Box(
        modifier = toggle.then(if (isPage) PageLine else Line),
        contentAlignment = if (isPage) Alignment.BottomStart else Alignment.CenterStart,
    ) {
        ChangingWords(sourcesLines(view), showing = "", Modifier.padding(end = 20.dp).clearAndSetSemantics {}, style = style)
        if (view.searching) return@Box Searching(takesFocus)
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                text = sourcesLine(view),
                style = style,
                color = colors.textSecondary,
                modifier = Modifier
                    .weight(1f, fill = false)
                    .then(if (canOpen) Modifier else takesFocus)
                    .semantics { liveRegion = LiveRegionMode.Polite },
            )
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
}

@Composable
private fun Unavailable(view: FfiPickView, isReady: Boolean, modifier: Modifier, onAsk: (String) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val noAnswer = stringResource(R.string.search_source_no_answer)
    val again = stringResource(R.string.downloads_try_again)
    Surface(
        shape = SoulbeetShapes.md,
        color = colors.surface,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier,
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
                    WordButton(again, "$again: ${service.name}", isReady) { onAsk(service.id) }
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

/** Nobody could say whether there are sources, which is not the same as none. */
@Composable
private fun NobodyAnswered(
    view: FfiPickView,
    why: FfiPickNoAnswer,
    @StringRes held: Int?,
    isAdmin: Boolean,
    focus: FocusRequester,
    onSearch: () -> Unit,
) {
    val (title, detail) = noAnswerWords(view, why, isAdmin)
    // With another source to choose the button is in the bar.
    val button = NoticeButton.TryAgain(view.searching, onSearch).takeIf { view.otherSource == null }
    Box {
        NoticeCard(
            title = title,
            detail = detail,
            focus = focus,
            isAway = true,
            button = button,
            held = held?.takeIf { button != null }?.let { stringResource(it) },
        )
        SpokenEnd("$title. $detail".takeUnless { view.searching })
    }
}

@Composable
private fun NothingFound(view: FfiPickView, @StringRes held: Int?, focus: FocusRequester, onSearch: () -> Unit) {
    val title = nothingFoundTitle(view)
    val detail = nothingFoundDetail(view)
    // With another source to choose the button is in the bar.
    val button = NoticeButton.TryAgain(working = false, onSearch).takeIf { view.otherSource == null }
    Box {
        NoticeCard(
            title = title,
            detail = detail,
            focus = focus,
            button = button,
            held = held?.takeIf { button != null }?.let { stringResource(it) },
        )
        SpokenEnd(listOfNotNull(title, detail).joinToString(". "))
    }
}

@Composable
private fun SearchAgain(isReady: Boolean, onClick: () -> Unit) {
    Box(Modifier.fillMaxWidth().padding(top = 4.dp), contentAlignment = Alignment.Center) {
        TextButton(
            onClick = onClick,
            enabled = isReady,
            modifier = Modifier
                .heightIn(min = 48.dp)
                .alpha(if (isReady) 1f else 0.5f),
        ) {
            Text(
                text = stringResource(R.string.android_search_search_again),
                style = pickText(15, 20f, FontWeight.Medium),
                color = LocalSoulbeetColors.current.textSecondary,
            )
        }
    }
}
