package org.soulbeet.app.ui.screens

import android.icu.text.MeasureFormat
import android.icu.util.Measure
import android.icu.util.MeasureUnit
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.TrendingUp
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.NumberFormat
import java.util.Locale
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ListMessage
import org.soulbeet.app.ui.components.LocalOpenOneStarDeletion
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.core.FfiLibraryInsights

private const val MOST = 8

/** The Stats section of the Library, counted on this device so that it is there offline too. */
internal fun LazyListScope.libraryStats(
    state: AppUiState,
    onRetry: () -> Unit,
    onRetryOneStar: () -> Unit,
    onPlaySong: (songId: String) -> Unit,
) {
    val stats = state.libraryInsights
    item(key = "library_stats") {
        when {
            stats != null && stats.tracks > 0u -> Stats(stats, state.oneStar, onRetryOneStar, onPlaySong)
            stats != null && state.hasLoadedLibrarySnapshot && !state.isCompletingInitialSync -> ListMessage(
                icon = Icons.AutoMirrored.Outlined.TrendingUp,
                title = stringResource(R.string.dashboard_empty_title),
            )
            stats == null && state.libraryInsightsFailed -> ListMessage(
                icon = Icons.Outlined.WarningAmber,
                title = stringResource(R.string.library_stats_failed),
                action = stringResource(R.string.modal_retry),
                onAction = onRetry,
                failed = true,
            )
            else -> LoadingLibraryNotice(stringResource(R.string.library_loading_stats))
        }
    }
}

@Composable
private fun Stats(
    stats: FfiLibraryInsights,
    oneStar: OneStarUi,
    onRetryOneStar: () -> Unit,
    onPlaySong: (songId: String) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val locale = LocalConfiguration.current.locales[0]
    fun number(value: ULong) = NumberFormat.getIntegerInstance(locale).format(value.toLong())
    fun share(part: ULong, whole: ULong) =
        NumberFormat.getPercentInstance(locale).format(if (whole == 0UL) 0.0 else part.toDouble() / whole.toDouble())

    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Figure(
            name = stringResource(R.string.library_title),
            value = number(stats.tracks),
            line = stringResource(
                R.string.dashboard_albums_and_artists,
                pluralStringResource(R.plurals.library_album_count, stats.albums.toInt(), stats.albums.toInt()),
                pluralStringResource(R.plurals.library_artist_count, stats.artists.toInt(), stats.artists.toInt()),
            ),
            end = stats.durationSecs.takeIf { it > 0u }
                ?.let { stringResource(R.string.dashboard_runtime, longDuration(it.toLong(), locale)) },
        )
        Figure(
            name = stringResource(R.string.dashboard_rating_health),
            value = share(stats.ratedTracks, stats.tracks),
            line = stringResource(
                R.string.dashboard_rated_unrated,
                number(stats.ratedTracks),
                number(stats.tracks - stats.ratedTracks),
            ),
            end = stats.averageRating.takeIf { stats.ratedTracks > 0u }?.let {
                "★ " + NumberFormat.getNumberInstance(locale).apply {
                    minimumFractionDigits = 1
                    maximumFractionDigits = 1
                }.format(it)
            },
            endColor = colors.gold,
        )
        Figure(
            name = stringResource(R.string.dashboard_total_plays),
            value = number(stats.plays),
            line = stats.topArtists.firstOrNull()?.let { stringResource(R.string.dashboard_top_artist, it.name) }
                ?: stringResource(R.string.dashboard_no_plays_yet),
        )
        Figure(
            name = stringResource(R.string.dashboard_genres_title),
            value = number(stats.genres.size.toULong()),
            line = stats.genres.firstOrNull()?.let { stringResource(R.string.dashboard_top_genre_line, it.name) }
                ?: stringResource(R.string.dashboard_no_genres_yet),
        )
        Block(stringResource(R.string.dashboard_rating_dist)) {
            val most = stats.ratingDistribution.maxOrNull() ?: 0UL
            stats.ratingDistribution.withIndex().reversed().forEach { (index, songs) ->
                Bar("${index + 1} ★", number(songs), songs, most, colors.gold)
            }
            OneStarState(oneStar, onRetryOneStar)
        }
        Block(stringResource(R.string.dashboard_top_genres), stringResource(R.string.dashboard_no_genres_indexed)
            .takeIf { stats.genres.isEmpty() }) {
            val top = stats.genres.take(MOST)
            for (genre in top) Bar(genre.name, number(genre.count), genre.count, top.first().count, colors.leafSolid)
        }
        Block(stringResource(R.string.dashboard_top_played_artists), stringResource(R.string.dashboard_no_artist_plays)
            .takeIf { stats.topArtists.isEmpty() }) {
            val top = stats.topArtists.take(MOST)
            for (artist in top) Bar(artist.name, plays(artist.count), artist.count, top.first().count, colors.leafSolid)
        }
        Block(stringResource(R.string.dashboard_most_played_tracks), stringResource(R.string.dashboard_no_track_plays)
            .takeIf { stats.topSongs.isEmpty() }) {
            Column {
                for (song in stats.topSongs.take(MOST)) {
                    Song(song.title, song.artist, plays(song.plays)) { onPlaySong(song.songId) }
                }
            }
        }
    }
}

@Composable
private fun plays(count: ULong) = pluralStringResource(R.plurals.care_n_plays, count.toInt(), count.toInt())

@Composable
private fun Card(content: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Surface(
        color = colors.surface,
        contentColor = colors.textPrimary,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(16.dp)) { content() }
    }
}

/** One number with its name above and what it is made of below. */
@Composable
private fun Figure(name: String, value: String, line: String, end: String? = null, endColor: Color? = null) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Card {
        Column(Modifier.semantics(mergeDescendants = true) {}) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(name, Modifier.weight(1f), colors.textSecondary, style = type.bodySm)
                if (end != null) Text(end, style = type.bodySm, color = endColor ?: colors.textSecondary)
            }
            Spacer(Modifier.height(8.dp))
            Text(value, style = type.titleLg.copy(fontSize = 26.sp, lineHeight = 30.sp), color = colors.textPrimary)
            Spacer(Modifier.height(4.dp))
            Text(line, style = type.bodySm, color = colors.textSecondary)
        }
    }
}

/** A list of numbers, or [none] while there is nothing to count. */
@Composable
private fun Block(title: String, none: String? = null, content: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Card {
        Text(title, Modifier.semantics { heading() }, colors.textPrimary, style = type.body)
        Spacer(Modifier.height(12.dp))
        if (none != null) {
            Text(none, style = type.bodySm, color = colors.textSecondary)
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { content() }
        }
    }
}

@Composable
private fun Bar(name: String, said: String, value: ULong, most: ULong, color: Color) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(Modifier.semantics(mergeDescendants = true) {}) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                text = name,
                style = type.bodySm,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Text(said, style = type.bodySm, color = colors.textSecondary)
        }
        Spacer(Modifier.height(6.dp))
        Box(Modifier.fillMaxWidth().height(6.dp).clip(SoulbeetShapes.full).background(colors.surfaceHighest)) {
            // The smallest number stays visible.
            val part = if (value == 0UL || most == 0UL) 0f else (value.toFloat() / most.toFloat()).coerceIn(0.02f, 1f)
            Box(Modifier.fillMaxWidth(part).height(6.dp).clip(SoulbeetShapes.full).background(color))
        }
    }
}

@Composable
private fun Song(title: String, artist: String, plays: String, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .reachesOver(start = 8.dp, end = 8.dp)
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .clickable(onClick = onClick)
            .heightIn(min = 56.dp)
            .padding(horizontal = 8.dp, vertical = 6.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = type.body, color = colors.textPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(artist, style = type.bodySm, color = colors.textSecondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Spacer(Modifier.width(12.dp))
        Text(plays, style = type.bodySm, color = colors.textSecondary)
    }
}

/**
 * Whether songs rated one star are deleted. It only tells, and leads to the setting. All its words
 * keep their room, so that nothing moves when the answer comes.
 */
@Composable
private fun OneStarState(ui: OneStarUi, onRetry: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    val onManage = LocalOpenOneStarDeletion.current
    val marked = SpanStyle(color = colors.gold, fontWeight = FontWeight.SemiBold)
    val sentences = listOf(
        R.string.dashboard_one_star_checking,
        R.string.dashboard_one_star_on,
        R.string.dashboard_one_star_off,
        R.string.dashboard_one_star_unknown,
    )
    val said = when (ui.enabled) {
        true -> R.string.dashboard_one_star_on
        false -> R.string.dashboard_one_star_off
        null -> if (ui.loading) R.string.dashboard_one_star_checking else R.string.dashboard_one_star_unknown
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }) {
            for (sentence in sentences) {
                val parts = stringResource(sentence).split("<strong>", "</strong>")
                val words = buildAnnotatedString {
                    parts.forEachIndexed { at, part -> if (at == 1) withStyle(marked) { append(part) } else append(part) }
                }
                Text(words, Modifier.shownIf(sentence == said), colors.textPrimary, style = style)
            }
        }
        Box(Modifier.reachesOver(start = 0.dp, end = 12.dp), contentAlignment = Alignment.CenterEnd) {
            for (action in listOf(R.string.dashboard_one_star_manage, R.string.modal_retry)) {
                val isShown = action == when {
                    ui.enabled != null -> R.string.dashboard_one_star_manage
                    ui.loading -> null
                    else -> R.string.modal_retry
                }
                TextButton(
                    onClick = { if (ui.enabled != null) onManage?.invoke() else onRetry() },
                    enabled = isShown,
                    colors = ButtonDefaults.textButtonColors(contentColor = colors.leafText),
                    modifier = Modifier.heightIn(min = 48.dp).shownIf(isShown),
                ) {
                    Text(stringResource(action), style = style.copy(fontWeight = FontWeight.SemiBold))
                }
            }
        }
    }
}

/** The two largest units, like 3d 4h. */
internal fun longDuration(secs: Long, locale: Locale): String {
    val minutes = secs / 60
    val hours = minutes / 60
    val parts = when {
        minutes == 0L -> listOf(Measure(secs, MeasureUnit.SECOND))
        hours == 0L -> listOf(Measure(minutes, MeasureUnit.MINUTE))
        hours < 48 -> listOf(Measure(hours, MeasureUnit.HOUR), Measure(minutes % 60, MeasureUnit.MINUTE))
        else -> listOf(Measure(hours / 24, MeasureUnit.DAY), Measure(hours % 24, MeasureUnit.HOUR))
    }.filterIndexed { index, part -> index == 0 || part.number.toLong() > 0 }
    return MeasureFormat.getInstance(locale, MeasureFormat.FormatWidth.NARROW).formatMeasures(*parts.toTypedArray())
}
