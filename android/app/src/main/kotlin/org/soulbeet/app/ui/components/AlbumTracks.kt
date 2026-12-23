package org.soulbeet.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CloudOff
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.screens.PlayingBars
import org.soulbeet.core.FfiTrack
import java.util.Locale

private val PreciseFormats = setOf("FLAC", "ALAC", "WAV", "AIFF")

/**
 * What the songs of an album have in common. It stands above them once, and their rows show only what
 * differs.
 */
data class AlbumFacts(
    val artist: String,
    /** Only if it is known for every song and the same for all. */
    val format: String?,
    /** All songs together, only if the length of each is known. */
    val lengthSecs: Long?,
) {
    /** The artist of [track], if it is not the one of the album. */
    fun guest(track: FfiTrack): String? =
        track.artistName.trim().takeIf { it.isNotEmpty() && !it.equals(artist, ignoreCase = true) }

    /** The format of [track], if the songs do not have one in common. */
    fun ownFormat(track: FfiTrack): String? = if (format == null) formatOf(track) else null

    companion object {
        fun of(artist: String, tracks: List<FfiTrack>): AlbumFacts {
            val first = tracks.firstOrNull()?.let(::formatOf)
            return AlbumFacts(
                artist = artist.trim(),
                format = first?.takeIf { tracks.all { track -> formatOf(track) == first } },
                lengthSecs = tracks.sumOf { it.durationSecs }
                    .takeIf { tracks.isNotEmpty() && tracks.all { track -> track.durationSecs > 0L } },
            )
        }

        /** The phone does not know the precision of a file, so it says nothing about it. */
        private fun formatOf(track: FfiTrack): String? {
            val name = track.suffix?.trim()?.uppercase(Locale.ROOT)?.takeIf { it.isNotEmpty() } ?: return null
            val rate = track.bitRate?.takeIf { it > 0L && name !in PreciseFormats }
            return if (rate == null) name else "$name $rate"
        }
    }
}

/** Song [number] on the page of its album. */
class AlbumSong(val track: FfiTrack, val number: Int, val facts: AlbumFacts, val isPlaying: Boolean)

/** The lines under the title of an album. Their room is there before its songs are. */
@Composable
internal fun AlbumFactLines(year: Long?, songs: Int, facts: AlbumFacts, isLoading: Boolean) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    if (facts.artist.isNotEmpty()) {
        Text(facts.artist, style = type.bodySm, color = colors.textSecondary)
    }
    if (isLoading) {
        val loading = stringResource(R.string.android_common_loading_tracks)
        Box(
            Modifier.height(18.dp).semantics { contentDescription = loading },
            contentAlignment = Alignment.CenterStart,
        ) {
            Box(Modifier.size(140.dp, 10.dp).background(colors.surfaceHigh, SoulbeetShapes.xs))
        }
    } else {
        Facts(
            listOfNotNull(
                year?.toString(),
                pluralStringResource(R.plurals.android_plural_tracks, songs, songs),
                facts.lengthSecs?.let { FormattingUtils.formatDurationSecs(it) },
                facts.format,
            ).map { fact -> { FactWord(fact, type.bodySm, colors.textMuted) } },
        )
    }
}

/** The line under the title of a song: its length first, then only what the album does not say. */
@Composable
internal fun AlbumSongFacts(song: AlbumSong, isUnavailable: Boolean) {
    val (track, facts) = song.track to song.facts
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val shown = buildList<@Composable () -> Unit> {
        if (track.durationSecs > 0L) {
            add { FactWord(FormattingUtils.formatDurationSecs(track.durationSecs), type.monoSm, colors.textMuted) }
        }
        if (isUnavailable) {
            add {
                Icon(
                    Icons.Rounded.CloudOff,
                    contentDescription = stringResource(R.string.track_row_not_cached_offline),
                    tint = colors.textMuted,
                    modifier = Modifier.size(16.dp),
                )
            }
        }
        if (track.userRating > 0L) add { CompactStarBadge(track.userRating.toInt()) }
        facts.ownFormat(track)?.let { add { FactWord(it, type.monoSm, colors.textMuted) } }
        // Last, because a long name takes lines of its own.
        facts.guest(track)?.let { add { FactWord(it, type.bodySm, colors.textSecondary) } }
    }
    Facts(shown)
}

@Composable
private fun FactWord(text: String, style: TextStyle, color: Color) = Text(text, style = style, color = color)

/** Facts in a row, each with its dot in front. The dot of the first one in a line is cut off with the edge. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Facts(facts: List<@Composable () -> Unit>) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val dot = with(LocalDensity.current) { 16.sp.toDp() }
    FlowRow(
        modifier = Modifier.semantics(mergeDescendants = true) {}.clipToBounds().startsBefore(dot),
    ) {
        facts.forEach { fact ->
            Row(Modifier.align(Alignment.CenterVertically), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.width(dot).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
                    Text("·", style = type.bodySm, color = colors.textDisabled)
                }
                fact()
            }
        }
    }
}

private fun Modifier.startsBefore(room: Dp) = layout { measurable, constraints ->
    val cut = room.roundToPx()
    val line = measurable.measure(constraints.copy(minWidth = 0, maxWidth = constraints.maxWidth + cut))
    layout((line.width - cut).coerceAtLeast(constraints.minWidth), line.height) { line.place(-cut, 0) }
}

/** The number of a song, or what the player does with it. The number starts where the cover above it does. */
@Composable
internal fun AlbumSongMark(song: AlbumSong, isCurrent: Boolean) {
    Box(Modifier.widthIn(min = 24.dp).clearAndSetSemantics {}, contentAlignment = Alignment.CenterStart) {
        when {
            isCurrent && song.isPlaying -> PlayingBars()
            isCurrent -> Icon(
                Icons.Rounded.Pause,
                contentDescription = null,
                tint = LocalSoulbeetColors.current.leafText,
                modifier = Modifier.size(14.dp),
            )
            else -> TrackIndexCell(song.number, textAlign = TextAlign.Start)
        }
    }
}

/** What a press on the song does, with all that its row says in signs. */
@Composable
internal fun albumSongLabel(song: AlbumSong, isCurrent: Boolean, isUnavailable: Boolean): String {
    val words = when {
        isUnavailable -> R.string.track_row_not_cached_number_aria
        isCurrent && song.isPlaying -> R.string.track_row_now_playing_number_aria
        isCurrent -> R.string.track_row_paused_number_aria
        else -> R.string.track_row_play_number_aria
    }
    return stringResource(words, song.number, song.track.title, song.track.artistName)
}

/** The place of a song that is not there yet, on the lines of the songs that come. */
@Composable
internal fun LoadingAlbumRow(modifier: Modifier = Modifier) {
    val bar = Modifier.background(LocalSoulbeetColors.current.surfaceHigh, SoulbeetShapes.xs)
    Row(
        modifier.fillMaxWidth().height(60.dp).clearAndSetSemantics {},
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(36.dp)) { Box(bar.size(8.dp, 10.dp)) }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(bar.size(160.dp, 12.dp))
            Box(bar.size(72.dp, 10.dp))
        }
    }
}
