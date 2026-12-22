package org.soulbeet.app.ui.screens

import android.text.format.DateFormat
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.MusicNote
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.text.NumberFormat
import java.util.Date
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LibraryTracksQueue
import org.soulbeet.app.R
import org.soulbeet.app.libraryTracksSettled
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.ListMessage
import org.soulbeet.app.ui.components.ListStatus
import org.soulbeet.app.ui.components.ListStatusText
import org.soulbeet.app.ui.components.ListStatusTone
import org.soulbeet.app.ui.components.LoadingSongRow
import org.soulbeet.app.ui.components.songRow
import org.soulbeet.app.ui.components.tabIcon
import org.soulbeet.app.ui.localizedLabel
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackSort

/** What the listener can do with the Tracks list as a whole. */
internal class LibraryTracksActions(
    val onType: (String) -> Unit,
    val onSubmit: () -> Unit,
    val onSort: (FfiTrackSort) -> Unit,
    val onReverse: () -> Unit,
    val onPlay: (LibraryTracksQueue) -> Unit,
    val onRetry: () -> Unit,
    val onLoadMore: () -> Unit,
)

/**
 * The Tracks section of the Library.
 *
 * @param gap what the list leaves between its items. The songs begin right under the status line.
 * @param row one song at its place. It is held while the songs do not answer the filter.
 */
internal fun LazyListScope.libraryTracks(
    state: AppUiState,
    ready: Boolean,
    gap: Dp,
    actions: LibraryTracksActions,
    row: @Composable (track: FfiTrack, held: Boolean, place: Modifier) -> Unit,
) {
    val status = state.libraryTracksStatus
    val settled = state.libraryTracksSettled
    item(key = "tracks_tools") {
        Column(Modifier.without(gap)) {
            FilterField(state.libraryTrackQuery, actions)
            Spacer(Modifier.height(8.dp))
            SortRow(state.libraryTrackSort, state.libraryTrackSortAsc, actions)
            Spacer(Modifier.height(8.dp))
            PlayRow(
                empty = state.libraryTracks.isEmpty(),
                enabled = settled && state.libraryTracks.isNotEmpty(),
                preparing = status.preparing,
                onPlay = actions.onPlay,
            )
            TracksStatus(state, ready, actions)
        }
    }
    when {
        state.libraryTracks.isNotEmpty() -> {
            itemsIndexed(state.libraryTracks, key = { _, t -> "trk_${t.id}" }) { index, track ->
                row(track, !settled, Modifier.songRow(gap, last = index == state.libraryTracks.lastIndex))
            }
            if (settled && state.libraryTracksHasMore) {
                item(key = "tracks_load_more") {
                    LoadMore(state, actions.onLoadMore)
                }
            }
        }
        !ready || (!settled && !status.failed && !status.retrying && status.shown == null) ->
            items(LOADING_ROWS, key = { "tracks_loading_$it" }) {
                LoadingSongRow(Modifier.songRow(gap, last = it == LOADING_ROWS.last()))
            }
        else -> item(key = "tracks_none") { NoTracks(state, settled, actions) }
    }
}

/** Gives back the space the list leaves below its items. */
internal fun Modifier.without(gap: Dp) = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints)
    layout(placeable.width, placeable.height - gap.roundToPx()) { placeable.place(0, 0) }
}

internal val LOADING_ROWS = (0 until 8).toList()

@Composable
private fun TracksStatus(state: AppUiState, ready: Boolean, actions: LibraryTracksActions) {
    val status = state.libraryTracksStatus
    val typed = state.libraryTrackQuery.trim()
    val nothing = state.libraryTracks.isEmpty()
    when {
        !ready && nothing -> ListStatus(
            text = ListStatusText(stringResource(R.string.android_library_syncing_tracks))
                .takeIf { state.isCompletingInitialSync },
            tone = if (state.isCompletingInitialSync) ListStatusTone.BUSY else ListStatusTone.QUIET,
        )
        state.libraryTracksSettled && (status.failed || status.syncFailed) -> {
            // A no-break space keeps "2:32 PM" on one line.
            val time = status.syncedAtMs?.let {
                DateFormat.getTimeFormat(LocalContext.current).format(Date(it)).replace(' ', '\u00A0')
            }
            ListStatus(
                text = ListStatusText(
                    time?.let { stringResource(R.string.library_refresh_failed, it) }
                        ?: stringResource(R.string.android_library_refresh_failed_short),
                ),
                tone = ListStatusTone.WARNING,
                onRetry = actions.onRetry,
            )
        }
        state.libraryTracksSettled -> {
            val total = state.libraryTracksTotal
            ListStatus(
                ListStatusText(
                    pluralStringResource(
                        if (typed.isEmpty()) {
                            R.plurals.android_plural_formatted_tracks
                        } else {
                            R.plurals.android_plural_matching_tracks
                        },
                        total.coerceAtMost(Int.MAX_VALUE.toLong()).toInt(),
                        NumberFormat.getIntegerInstance().format(total),
                    ),
                ),
                saidBelow = nothing,
            )
        }
        // The place of the songs says it.
        nothing && (status.failed || (status.shown == null && typed.isEmpty())) -> ListStatus(null)
        else -> {
            // Offline Only asks for other songs, not for another order.
            val sorting = status.shown?.let { it.text == typed && it.offlineOnly == state.config.offlineOnly } == true
            ListStatus(
                text = when {
                    sorting && status.failed -> ListStatusText(stringResource(R.string.library_sort_failed))
                    sorting -> ListStatusText(stringResource(R.string.library_sorting_tracks))
                    typed.isEmpty() && status.failed ->
                        ListStatusText(stringResource(R.string.library_load_tracks_failed))
                    typed.isEmpty() -> ListStatusText(stringResource(R.string.library_loading_all_tracks))
                    status.failed -> ListStatusText.quoting(typed) {
                        stringResource(R.string.library_search_failed, it)
                    }
                    else -> ListStatusText.quoting(typed) { stringResource(R.string.library_searching_for, it) }
                },
                tone = if (status.failed) ListStatusTone.WARNING else ListStatusTone.BUSY,
                onRetry = actions.onRetry.takeIf { status.failed },
            )
        }
    }
}

@Composable
private fun FilterField(text: String, actions: LibraryTracksActions) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val focusManager = LocalFocusManager.current
    val name = stringResource(R.string.library_filter_tracks_aria)
    OutlinedTextField(
        value = text,
        onValueChange = actions.onType,
        placeholder = {
            Text(
                text = stringResource(R.string.library_filter_tracks_placeholder),
                style = type.body,
                color = colors.textMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        leadingIcon = {
            Icon(
                imageVector = AppTab.SEARCH.tabIcon(),
                contentDescription = null,
                tint = colors.textMuted,
                // The label of the field. A description of the field itself would be read out
                // instead of what is typed.
                modifier = Modifier.size(20.dp).semantics { this.text = AnnotatedString(name) },
            )
        },
        trailingIcon = {
            // The place stays without the button, so no letter ever runs under it.
            Box(Modifier.size(48.dp)) {
                if (text.isNotEmpty()) {
                    IconButton(onClick = { actions.onType("") }, modifier = Modifier.size(48.dp)) {
                        Icon(
                            imageVector = Icons.Filled.Close,
                            contentDescription = stringResource(R.string.library_clear_filter),
                            tint = colors.textSecondary,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }
        },
        singleLine = true,
        shape = SoulbeetShapes.full,
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = colors.leafSolid,
            unfocusedBorderColor = colors.borderDefault,
            focusedContainerColor = colors.surfaceHighest,
            unfocusedContainerColor = colors.surface,
            focusedTextColor = colors.textPrimary,
            unfocusedTextColor = colors.textPrimary,
            cursorColor = colors.leafSolid,
        ),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(
            onSearch = {
                focusManager.clearFocus()
                actions.onSubmit()
            },
        ),
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun SortRow(sort: FfiTrackSort, ascending: Boolean, actions: LibraryTracksActions) {
    val colors = LocalSoulbeetColors.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        val direction = stringResource(
            if (ascending) R.string.android_library_sort_asc_cd else R.string.android_library_sort_desc_cd,
        )
        Chip(
            onClick = actions.onReverse,
            color = colors.surfaceHigh,
            border = colors.borderDefault,
            modifier = Modifier.semantics { contentDescription = direction },
        ) {
            Direction(ascending)
        }
        LazyRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.weight(1f),
        ) {
            items(FfiTrackSort.entries) { option ->
                val selected = option == sort
                Chip(
                    onClick = { actions.onSort(option) },
                    color = if (selected) colors.leafSurface else colors.surface,
                    border = if (selected) colors.leafText.copy(alpha = 0.45f) else colors.borderSubtle,
                    modifier = Modifier.semantics { this.selected = selected },
                ) {
                    Text(
                        text = option.localizedLabel(),
                        style = LocalSoulbeetTypography.current.bodySm,
                        color = if (selected) colors.leafText else colors.textSecondary,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
    }
}

/** Drawn 36 high in a target of 48. */
@Composable
private fun Chip(
    onClick: () -> Unit,
    color: Color,
    border: Color,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Surface(
        onClick = onClick,
        color = color,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, border),
        modifier = modifier.heightIn(min = 36.dp),
    ) {
        Box(Modifier.padding(horizontal = 12.dp, vertical = 8.dp), contentAlignment = Alignment.Center) { content() }
    }
}

@Composable
private fun Direction(ascending: Boolean) {
    val colors = LocalSoulbeetColors.current
    val words = listOf(R.string.library_sort_asc_short, R.string.library_sort_desc_short)
        .map { stringResource(it) }
    CompositionLocalProvider(LocalContentColor provides colors.leafText) {
        ChangingWords(
            words = words,
            showing = words[if (ascending) 0 else 1],
            modifier = Modifier.clearAndSetSemantics {},
            style = LocalSoulbeetTypography.current.monoXs.copy(color = colors.textSecondary),
            // The arrow and the start of the word stay where they are when the order turns.
            contentAlignment = Alignment.CenterStart,
            icon = if (ascending) Icons.Filled.ArrowUpward else Icons.Filled.ArrowDownward,
        )
    }
}

@Composable
private fun PlayRow(
    empty: Boolean,
    enabled: Boolean,
    preparing: LibraryTracksQueue?,
    onPlay: (LibraryTracksQueue) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.body
    val playAll = stringResource(R.string.android_common_play_all)
    val shuffle = stringResource(R.string.android_common_shuffle)
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val measurer = rememberTextMeasurer()
        val density = LocalDensity.current
        // Shuffle gives up its word first. Never a second row.
        val (playAllWord, shuffleWord) = remember(playAll, shuffle, maxWidth, density) {
            with(density) {
                fun pill(word: String) =
                    measurer.measure(word, style.copy(fontWeight = FontWeight.SemiBold)).size.width.toDp() + 60.dp
                val room = maxWidth - 8.dp
                Pair(pill(playAll) + 48.dp <= room, pill(playAll) + pill(shuffle) <= room)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PlayPill(
                icon = Icons.Filled.PlayArrow,
                label = playAll,
                worded = playAllWord,
                enabled = enabled && preparing != LibraryTracksQueue.SHUFFLE,
                working = preparing == LibraryTracksQueue.PLAY_ALL,
                // Nothing to play has no main button, so that the one that helps stands out.
                color = if (empty) colors.surfaceHigh else colors.leafSolid,
                ink = if (empty) colors.textPrimary else colors.leafInk,
                border = if (empty) BorderStroke(1.dp, colors.borderDefault) else null,
                onClick = { onPlay(LibraryTracksQueue.PLAY_ALL) },
            )
            PlayPill(
                icon = Icons.Filled.Shuffle,
                label = shuffle,
                worded = shuffleWord,
                enabled = enabled && preparing != LibraryTracksQueue.PLAY_ALL,
                working = preparing == LibraryTracksQueue.SHUFFLE,
                color = colors.surfaceHigh,
                ink = colors.textPrimary,
                border = BorderStroke(1.dp, colors.borderDefault),
                onClick = { onPlay(LibraryTracksQueue.SHUFFLE) },
            )
        }
    }
}

@Composable
internal fun PlayPill(
    icon: ImageVector,
    label: String,
    worded: Boolean,
    enabled: Boolean,
    working: Boolean,
    color: Color,
    ink: Color,
    border: BorderStroke?,
    /** Its icon turns while it works, in place of a spinner. */
    turns: Boolean = false,
    onClick: () -> Unit,
) {
    val busy = stringResource(R.string.android_common_loading)
    Surface(
        onClick = { if (!working) onClick() },
        enabled = enabled,
        color = color,
        contentColor = ink,
        shape = SoulbeetShapes.full,
        border = border,
        modifier = Modifier
            .alpha(if (enabled) 1f else 0.5f)
            .semantics {
                if (!worded) contentDescription = label
                if (working) stateDescription = busy
            },
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = 48.dp)
                .padding(horizontal = if (worded) 16.dp else 15.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (working && !turns) {
                CircularProgressIndicator(color = ink, strokeWidth = 2.dp, modifier = Modifier.size(18.dp))
            } else {
                Icon(imageVector = icon, contentDescription = null, modifier = Modifier.size(18.dp).turning(working))
            }
            if (worded) {
                Text(
                    text = label,
                    style = LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold),
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}

/** Goes round once a second while it is [on]. */
@Composable
private fun Modifier.turning(on: Boolean): Modifier {
    if (!on) return this
    val angle by rememberInfiniteTransition(label = "turning").animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(tween(1_000, easing = LinearEasing)),
        label = "turning",
    )
    return graphicsLayer { rotationZ = angle }
}

@Composable
private fun NoTracks(state: AppUiState, settled: Boolean, actions: LibraryTracksActions) {
    val status = state.libraryTracksStatus
    val typed = state.libraryTrackQuery.trim()
    val shown = status.shown?.text.orEmpty()
    val failed = !settled && (status.failed || status.retrying)
    val noMatch = !failed && shown.isNotEmpty()
    val offline = !failed && !noMatch && state.config.offlineOnly
    val failure = if (typed.isEmpty()) {
        stringResource(R.string.library_load_tracks_failed)
    } else {
        stringResource(R.string.library_search_failed, typed)
    }
    ListMessage(
        icon = when {
            failed -> Icons.Outlined.WarningAmber
            noMatch -> AppTab.SEARCH.tabIcon()
            offline -> Icons.Outlined.CloudOff
            else -> Icons.Outlined.MusicNote
        },
        title = when {
            failed -> failure
            noMatch -> stringResource(R.string.library_empty_tracks_query, shown)
            offline -> stringResource(R.string.android_library_no_downloads_offline)
            else -> stringResource(R.string.library_empty_tracks_none)
        },
        modifier = Modifier.padding(top = 8.dp).alpha(if (settled || failed) 1f else 0.7f),
        line = if (offline) stringResource(R.string.android_library_no_downloads_offline_hint) else null,
        action = when {
            failed -> stringResource(R.string.modal_retry)
            noMatch -> stringResource(R.string.library_clear_filter)
            else -> null
        },
        actionIcon = if (failed) Icons.Filled.Refresh else Icons.Filled.Close,
        onAction = { if (failed) actions.onRetry() else actions.onType("") },
        busy = status.retrying,
        failed = failed,
        roomFor = failure,
    )
}

/** One button for more songs, its spinner and Retry. */
@Composable
private fun LoadMore(state: AppUiState, onLoadMore: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val status = state.libraryTracksStatus
    val numbers = NumberFormat.getIntegerInstance()
    val more = stringResource(
        R.string.library_load_more_tracks_of,
        numbers.format(state.libraryTracks.size),
        numbers.format(state.libraryTracksTotal),
    )
    val retry = stringResource(R.string.modal_retry)
    val loading = stringResource(R.string.modal_loading_more)
    val problem = stringResource(R.string.library_load_more_failed)
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Surface(
            onClick = { if (!status.loadingMore) onLoadMore() },
            color = colors.surfaceHigh,
            contentColor = colors.textPrimary,
            shape = SoulbeetShapes.full,
            border = BorderStroke(1.dp, colors.borderDefault),
            modifier = Modifier.semantics { if (status.moreFailed) stateDescription = problem },
        ) {
            Box(Modifier.heightIn(min = 48.dp).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) {
                ChangingWords(
                    words = listOf(more, retry),
                    showing = when {
                        status.loadingMore -> loading
                        status.moreFailed -> retry
                        else -> more
                    },
                    working = loading,
                    style = LocalSoulbeetTypography.current.body
                        .copy(fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center),
                )
            }
        }
    }
}
