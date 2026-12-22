package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.FavoriteBorder
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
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
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.R as MediaR

private val Gap = 8.dp
/** Widest a round button gets. */
private val Circle = 48.dp
/** Words are kept or left out for a count this long, so no button changes when songs come or go. */
private const val WIDEST_COUNT = 9999

/** How long the place of a song that left takes no press on the heart that moved there. */
private const val SECOND_PRESS_MS = 500L

/**
 * A song leaves the favorites with its heart, and the next one stands where it was. The second
 * press of a double tap is not meant for that one.
 */
internal class LeavingSongs {
    private var last: Pair<String, Long>? = null

    fun takes(songId: String, now: Long): Boolean {
        val tooSoon = last?.let { (left, at) -> left != songId && now - at in 0 until SECOND_PRESS_MS } ?: false
        if (!tooSoon) last = songId to now
        return !tooSoon
    }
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
    row: @Composable (index: Int, track: FfiTrack, place: Modifier) -> Unit,
) {
    val songs = state.starredTracks
    val why = if (songs.isEmpty()) state.noFavorites() else null
    item(key = "starred_action_bar") {
        FavoritesLine(
            count = songs.size.takeIf { why == null || why == NoFavorites.NONE },
            held = songs.isEmpty(),
            refreshFailed = songs.isNotEmpty() && state.favoritesFailed && !state.config.offlineOnly,
            actions = actions,
            modifier = Modifier.without(if (why == null || why == NoFavorites.LOADING) gap - Gap else gap),
        )
    }
    when (why) {
        null -> itemsIndexed(songs, key = { _, track -> "star_${track.id}" }) { index, track ->
            row(index, track, Modifier.songRow(gap, last = index == songs.lastIndex))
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
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val playAll = stringResource(R.string.android_common_play_all)
    val shuffle = stringResource(R.string.android_common_shuffle)
    val failed = stringResource(R.string.library_favorites_refresh_failed)
    val widest = countText(WIDEST_COUNT)
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val measurer = rememberTextMeasurer()
        val density = LocalDensity.current
        // Shuffle gives up its word first. Never a second row.
        val (playWord, shuffleWord) = remember(maxWidth, density, refreshFailed, playAll, shuffle, failed, widest) {
            with(density) {
                fun wide(word: String, style: TextStyle) = measurer.measure(word, style).size.width.toDp()
                val bold = type.body.copy(fontWeight = FontWeight.SemiBold)
                val said = if (refreshFailed) wide(failed, type.bodySm) + Circle else wide(widest, type.bodySm)
                val room = maxWidth - said - Gap * 2
                val play = wide(playAll, bold) + 60.dp
                Pair(play + Circle <= room, play + wide(shuffle, bold) + 60.dp <= room)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(Gap), verticalAlignment = Alignment.CenterVertically) {
            ListStatus(
                text = if (refreshFailed) ListStatusText(failed) else count?.let { ListStatusText(countText(it)) },
                tone = if (refreshFailed) ListStatusTone.WARNING else ListStatusTone.QUIET,
                onRetry = actions.onRetry.takeIf { refreshFailed },
                // The button of the line reaches this far past it.
                modifier = Modifier.weight(1f).padding(end = if (refreshFailed) 14.dp else 0.dp),
            )
            PlayPill(
                icon = Icons.Filled.PlayArrow,
                label = playAll,
                worded = playWord,
                enabled = !held,
                working = false,
                color = colors.leafSolid,
                ink = colors.leafInk,
                border = null,
                onClick = { actions.onPlay(false) },
            )
            PlayPill(
                icon = Icons.Filled.Shuffle,
                label = shuffle,
                worded = shuffleWord,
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
            // A music server is linked on the website. The device may have no browser.
            onAction = { runCatching { links.openUri(account) } },
        )
        NoFavorites.OFFLINE -> ListMessage(
            icon = Icons.Outlined.CloudOff,
            title = stringResource(R.string.modal_offline_only),
            line = stringResource(R.string.library_favorites_offline_hint),
            action = stringResource(MediaR.string.player_go_online),
            onAction = actions.onGoOnline,
        )
        NoFavorites.FAILED -> ListMessage(
            icon = Icons.Outlined.WarningAmber,
            title = stringResource(R.string.library_favorites_failed),
            line = stringResource(R.string.library_favorites_failed_hint),
            action = stringResource(R.string.modal_retry),
            onAction = actions.onRetry,
            busy = state.isSyncing,
            failed = true,
        )
        NoFavorites.NONE -> ListMessage(
            icon = Icons.Outlined.FavoriteBorder,
            title = stringResource(R.string.library_no_starred_yet),
            line = stringResource(R.string.library_favorites_none_hint),
            action = stringResource(R.string.library_favorites_find),
            onAction = actions.onFindSong,
        )
        NoFavorites.LOADING -> Unit
    }
}
