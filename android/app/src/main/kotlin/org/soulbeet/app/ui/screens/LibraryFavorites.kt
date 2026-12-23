package org.soulbeet.app.ui.screens

import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Box
import androidx.compose.material3.Icon
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material3.LocalTextStyle
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.outlined.CloudDone
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.FavoriteBorder
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.text.NumberFormat
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.NoFavorites
import org.soulbeet.app.R
import org.soulbeet.app.favoritesFailed
import org.soulbeet.app.noFavorites
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.ui.components.ListMessage
import org.soulbeet.app.ui.components.ListStatus
import org.soulbeet.app.ui.components.ListStatusText
import org.soulbeet.app.ui.components.ListStatusTone
import org.soulbeet.app.ui.components.LoadingSongRow
import org.soulbeet.app.ui.components.songRow
import org.soulbeet.app.ui.components.tabIcon
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.R as MediaR

private val Gap = 8.dp
/** Widest a round button gets. */
private val Circle = 48.dp
/** Words are kept or left out for a count this long, so no button changes when songs come or go. */
private const val WIDEST_COUNT = 9999

/** Widths of what the line shows in words. */
internal data class FavoritesWidths(
    val count: Dp,
    /** The reason of a failure in two lines. */
    val reason: Dp,
    val reasonInOne: Dp,
    val retry: Dp,
    val play: Dp,
    val shuffle: Dp,
) {
    /**
     * The same with a count and with a failure, so that no button changes its shape or place.
     * Shuffle loses its word first.
     */
    fun words(room: Dp): FavoritesWords {
        // Whole pixels are less exact than the room.
        val left = room + 0.5.dp - Gap * 2
        val forButtons = left - maxOf(count, reason + Gap + Circle)
        val wordedPlay = play + Circle <= forButtons
        val wordedShuffle = play + shuffle <= forButtons
        val beside = left - (if (wordedPlay) play else Circle) - (if (wordedShuffle) shuffle else Circle)
        return FavoritesWords(
            play = wordedPlay,
            shuffle = wordedShuffle,
            retry = reasonInOne + Gap + retry <= beside,
            inTwoLines = reasonInOne + Gap + Circle > beside,
            reason = reason + Gap + Circle <= beside,
        )
    }
}

/** Which buttons keep their word, and whether the reason needs both of its lines. */
internal data class FavoritesWords(
    val play: Boolean,
    val shuffle: Boolean,
    val retry: Boolean,
    val inTwoLines: Boolean,
    /** Without it a sign stands for the reason, which is read out. */
    val reason: Boolean = true,
)

/** This text in two lines of about the same width. */
internal fun String.halves(): Pair<String, String> {
    val space = indices.filter { this[it] == ' ' }.minByOrNull { maxOf(it, length - it - 1) } ?: return this to ""
    return take(space) to drop(space + 1)
}

internal class FavoritesActions(
    /** Plays all of them, shuffled or in their order. */
    val onPlay: (shuffled: Boolean) -> Unit,
    val onRetry: () -> Unit,
    val onFindSong: () -> Unit,
    val onGoOnline: () -> Unit,
)

/**
 * The Favorites section of the Library.
 *
 * @param gap what the list leaves between its items.
 */
internal fun LazyListScope.libraryFavorites(
    state: AppUiState,
    gap: Dp,
    actions: FavoritesActions,
    row: @Composable (track: FfiTrack, place: Modifier) -> Unit,
) {
    val songs = state.starredTracks
    val why = if (songs.isEmpty()) state.noFavorites() else null
    item(key = "starred_action_bar") {
        FavoritesLine(
            count = songs.size.takeIf { why == null || why == NoFavorites.NONE },
            held = songs.isEmpty(),
            refreshFailed = songs.isNotEmpty() && state.favoritesFailed && !state.config.offlineOnly,
            busy = state.isSyncing,
            actions = actions,
            modifier = Modifier.without(gap - Gap),
        )
    }
    when (why) {
        null -> itemsIndexed(songs, key = { _, track -> "star_${track.id}" }) { index, track ->
            row(track, Modifier.songRow(gap, last = index == songs.lastIndex))
        }
        NoFavorites.LOADING -> items(LOADING_ROWS, key = { "starred_loading_$it" }) {
            val place = Modifier.songRow(gap, last = it == LOADING_ROWS.last())
            val loading = stringResource(R.string.android_library_loading_starred)
            LoadingSongRow(if (it == 0) place.semantics { contentDescription = loading } else place)
        }
        else -> item(key = "starred_none") { NoFavoritesMessage(why, state, actions) }
    }
}

/** How many favorites there are, Play All and Shuffle. Always there and always as high. */
@Composable
internal fun FavoritesLine(
    /** Null until it is known. */
    count: Int?,
    held: Boolean,
    refreshFailed: Boolean,
    actions: FavoritesActions,
    modifier: Modifier = Modifier,
    /** They are asked for. */
    busy: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val playAll = stringResource(R.string.share_play_all)
    val shuffle = stringResource(R.string.player_shuffle)
    val retry = stringResource(R.string.modal_retry)
    val failed = stringResource(R.string.library_favorites_refresh_failed)
    val widest = countText(WIDEST_COUNT)
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val measurer = rememberTextMeasurer()
        val density = LocalDensity.current
        val drawn = LocalTextStyle.current
        val widths = remember(density, playAll, shuffle, retry, failed, widest) {
            with(density) {
                fun wide(word: String, style: TextStyle) = measurer.measure(word, drawn.merge(style)).size.width.toDp()
                val bold = type.body.copy(fontWeight = FontWeight.SemiBold)
                val (first, second) = failed.halves()
                FavoritesWidths(
                    count = wide(widest, type.bodySm),
                    reason = maxOf(wide(first, type.bodySm), wide(second, type.bodySm)),
                    reasonInOne = wide(failed, type.bodySm),
                    retry = wide(retry, bold) + 60.dp,
                    play = wide(playAll, bold) + 60.dp,
                    shuffle = wide(shuffle, bold) + 60.dp,
                )
            }
        }
        val words = widths.words(maxWidth)
        Row(horizontalArrangement = Arrangement.spacedBy(Gap), verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(Gap),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (refreshFailed && !words.reason) {
                    Box(Modifier.weight(1f, fill = false).heightIn(min = 48.dp), contentAlignment = Alignment.CenterStart) {
                        Icon(
                            Icons.Outlined.ErrorOutline,
                            contentDescription = failed,
                            tint = colors.gold,
                            modifier = Modifier.size(20.dp).semantics { liveRegion = LiveRegionMode.Polite },
                        )
                    }
                } else ListStatus(
                    text = if (refreshFailed) ListStatusText(failed) else count?.let { ListStatusText(countText(it)) },
                    tone = if (refreshFailed) ListStatusTone.WARNING else ListStatusTone.QUIET,
                    // It ends where the words end, for Retry.
                    modifier = if (refreshFailed) {
                        Modifier
                            .weight(1f, fill = false)
                            .widthIn(max = if (words.inTwoLines) widths.reason else widths.reasonInOne)
                    } else {
                        Modifier.weight(1f)
                    },
                )
                if (refreshFailed) {
                    PlayPill(
                        icon = Icons.Filled.Refresh,
                        label = retry,
                        worded = words.retry,
                        enabled = true,
                        working = busy,
                        turns = true,
                        color = Color.Transparent,
                        ink = colors.textPrimary,
                        border = null,
                        onClick = actions.onRetry,
                    )
                }
            }
            PlayPill(
                icon = Icons.Filled.PlayArrow,
                label = playAll,
                worded = words.play,
                enabled = !held,
                working = false,
                // Nothing to play has no main button, so that the one that helps stands out.
                color = if (held) colors.surfaceHigh else colors.leafSolid,
                ink = if (held) colors.textPrimary else colors.leafInk,
                border = if (held) BorderStroke(1.dp, colors.borderDefault) else null,
                onClick = { actions.onPlay(false) },
            )
            PlayPill(
                icon = Icons.Filled.Shuffle,
                label = shuffle,
                worded = words.shuffle,
                enabled = !held,
                working = false,
                color = colors.surfaceHigh,
                ink = colors.textPrimary,
                border = BorderStroke(1.dp, colors.borderDefault),
                onClick = { actions.onPlay(true) },
            )
        }
    }
}

@Composable
private fun countText(count: Int): String = pluralStringResource(
    R.plurals.library_starred_track_count,
    count,
    NumberFormat.getIntegerInstance(LocalConfiguration.current.locales[0]).format(count),
)

/** Stands in the place of the favorites while there are none, with the one thing to do next. */
@Composable
private fun NoFavoritesMessage(why: NoFavorites, state: AppUiState, actions: FavoritesActions) {
    val links = LocalUriHandler.current
    val account = "${state.config.serverUrl.trimEnd('/')}/settings?tab=account"
    when (why) {
        NoFavorites.UNLINKED -> ListMessage(
            icon = Icons.Outlined.FavoriteBorder,
            title = stringResource(R.string.library_favorites_unlinked),
            line = stringResource(R.string.library_favorites_unlinked_hint),
            action = stringResource(R.string.library_favorites_connect),
            actionIcon = Icons.Outlined.Settings,
            // A music server is linked on the website. The device may have no browser.
            onAction = { runCatching { links.openUri(account) } },
        )
        NoFavorites.OFFLINE -> ListMessage(
            icon = Icons.Outlined.CloudOff,
            title = stringResource(R.string.modal_offline_only),
            line = stringResource(R.string.library_favorites_offline_hint),
            action = stringResource(MediaR.string.player_go_online),
            actionIcon = Icons.Outlined.CloudDone,
            onAction = actions.onGoOnline,
        )
        NoFavorites.FAILED -> ListMessage(
            icon = Icons.Outlined.WarningAmber,
            title = stringResource(R.string.library_favorites_failed),
            line = stringResource(R.string.library_favorites_failed_hint),
            action = stringResource(R.string.modal_retry),
            actionIcon = Icons.Filled.Refresh,
            onAction = actions.onRetry,
            busy = state.isSyncing,
            failed = true,
        )
        NoFavorites.NONE -> ListMessage(
            icon = Icons.Outlined.FavoriteBorder,
            title = stringResource(R.string.library_no_starred_yet),
            line = stringResource(R.string.library_favorites_none_hint),
            action = stringResource(R.string.library_favorites_find),
            actionIcon = AppTab.SEARCH.tabIcon(),
            onAction = actions.onFindSong,
        )
        NoFavorites.LOADING -> Unit
    }
}
