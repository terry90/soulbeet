package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CloudOff
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.inset
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.ui.screens.PlayingBars
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.waitsForDecision
import java.util.Locale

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
            val rate = track.bitRate?.takeIf { it > 0L && !track.isLossless }
            return if (rate == null) name else "$name $rate"
        }
    }
}

/** Song [number] on the page of its album. */
class AlbumSong(
    val track: FfiTrack,
    val number: Int,
    val numberWidth: Dp,
    val facts: AlbumFacts,
    val isPlaying: Boolean,
    /** It waits for Drop or Keep, or did so on this page. */
    val hadChoices: Boolean,
    /** That it leaves soon. */
    val leaves: String?,
)

/**
 * The numbers that the files of an album say, by the ids of its songs, if it has one disc and every
 * song a number of its own. Without them a song has the number of its place.
 */
internal fun numbersOfFiles(tracks: List<FfiTrack>): Map<String, Int> {
    val numbers = tracks.mapNotNull { it.trackNumber?.takeIf { number -> number > 0L }?.toInt() }
    val discs = tracks.mapTo(HashSet()) { it.discNumber?.takeIf { disc -> disc > 0L } ?: 1L }
    if (discs.size > 1 || numbers.size < tracks.size || numbers.toSet().size < numbers.size) return emptyMap()
    return tracks.map { it.id }.zip(numbers).toMap()
}

/** What the page of an album has shown. It keeps the room for that, so nothing moves after a decision. */
internal class AlbumPage {
    private val daysLeft = HashMap<String, Long?>()
    private var lastNumber = 0

    fun remember(track: FfiTrack, days: Long?) {
        if (track.waitsForDecision) daysLeft[track.id] = days ?: daysLeft[track.id]
    }

    fun hadChoices(track: FfiTrack): Boolean = track.id in daysLeft

    fun daysLeft(track: FfiTrack): Long? = daysLeft[track.id]

    /** One width for the numbers of all songs, so that their titles stand on one line. */
    @Composable
    fun numberWidth(last: Int): Dp {
        lastNumber = maxOf(lastNumber, last)
        val measurer = rememberTextMeasurer()
        val style = LocalSoulbeetTypography.current.monoSm
        val density = LocalDensity.current
        return remember(lastNumber, style, density) {
            with(density) { measurer.measure("$lastNumber", style).size.width.toDp() }.coerceAtLeast(24.dp)
        }
    }
}

/** How long a new song still waits, for its last three days. */
@Composable
internal fun expiringLabel(daysLeft: Long?): String? = when {
    daysLeft == null || daysLeft > 3 -> null
    daysLeft == 0L -> stringResource(R.string.player_expires_today)
    else -> stringResource(R.string.player_days_left_short, daysLeft.toInt())
}

/** The lines under the title of an album. The usual words hold their room, before and after they are known. */
@Composable
internal fun AlbumFactLines(year: Long?, songs: Int, facts: AlbumFacts, isLoading: Boolean) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    if (facts.artist.isNotEmpty()) {
        Text(facts.artist, style = type.bodySm, color = colors.textSecondary)
    }
    val known = listOfNotNull(
        year?.takeIf { it > 0L }?.toString(),
        pluralStringResource(R.plurals.android_plural_tracks, songs, songs),
    )
    val loading = stringResource(R.string.android_common_loading_tracks)
    Box {
        Facts(
            (known + listOf("42:00", "MP3 320")).map { word -> Fact { WordToCome(word, type.bodySm) } },
            Modifier
                .clearAndSetSemantics { if (isLoading) contentDescription = loading }
                .alpha(if (isLoading) 1f else 0f),
        )
        if (!isLoading) {
            val words = known + listOfNotNull(facts.lengthSecs?.let { FormattingUtils.formatDurationSecs(it) }, facts.format)
            Facts(
                words.map { word -> Fact { FactWord(word, type.bodySm, colors.textMuted) } },
                Modifier.semantics(mergeDescendants = true) {},
            )
        }
    }
}

/** The line under the title of a song: its length first, then only what the album does not say. */
@Composable
internal fun AlbumSongFacts(song: AlbumSong, isUnavailable: Boolean) {
    val (track, facts) = song.track to song.facts
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val shown = buildList {
        if (track.durationSecs > 0L) {
            add(Fact { FactWord(FormattingUtils.formatDurationSecs(track.durationSecs), type.monoSm, colors.textMuted) })
        }
        if (isUnavailable) {
            add(
                Fact {
                    // The name of the row says it.
                    Icon(
                        Icons.Rounded.CloudOff,
                        contentDescription = null,
                        tint = colors.textMuted,
                        modifier = Modifier.size(16.dp).testTag("NotOnThisPhone"),
                    )
                },
            )
        } else if (track.userRating > 0L) {
            add(Fact { CompactStarBadge(track.userRating.toInt()) })
        }
        facts.ownFormat(track)?.let { add(Fact { FactWord(it, type.monoSm, colors.textMuted) }) }
        // A long name takes lines of its own.
        facts.guest(track)?.let { add(Fact { FactWord(it, type.bodySm, colors.textSecondary) }) }
        song.leaves?.let { words ->
            // Unseen after the song was kept.
            add(
                Fact(isSeen = track.waitsForDecision) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        Icon(Icons.Rounded.Schedule, contentDescription = null, tint = colors.gold, modifier = Modifier.size(12.dp))
                        FactWord(words, type.monoSm.copy(fontWeight = FontWeight.SemiBold), colors.gold)
                    }
                },
            )
        }
    }
    Facts(shown)
}

private class Fact(val isSeen: Boolean = true, val content: @Composable () -> Unit)

@Composable
private fun FactWord(text: String, style: TextStyle, color: Color) = Text(text, style = style, color = color)

/** A word before it is known: a grey bar, lower than the line whose place it holds. */
@Composable
private fun WordToCome(text: String, style: TextStyle) {
    val color = LocalSoulbeetColors.current.surfaceHigh
    Text(
        text,
        style = style,
        color = Color.Transparent,
        maxLines = 1,
        modifier = Modifier.drawBehind {
            inset(horizontal = 0f, vertical = 3.dp.toPx()) { drawRoundRect(color, cornerRadius = CornerRadius(4.dp.toPx())) }
        },
    )
}

/** Facts in a row, each with its dot in front. The dot of the first one in a line is cut off with the edge. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Facts(facts: List<Fact>, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val dot = with(LocalDensity.current) { 16.sp.toDp() }
    FlowRow(
        modifier = modifier.clipToBounds().startsBefore(dot),
    ) {
        facts.forEach { fact ->
            val seen = if (fact.isSeen) Modifier else Modifier.alpha(0f).clearAndSetSemantics {}
            Row(seen.align(Alignment.CenterVertically), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.width(dot).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
                    Text("·", style = type.bodySm, color = colors.textDisabled)
                }
                fact.content()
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
    Box(Modifier.width(song.numberWidth).clearAndSetSemantics {}, contentAlignment = Alignment.CenterStart) {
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
internal fun LoadingAlbumRow(numberWidth: Dp, modifier: Modifier = Modifier) {
    val type = LocalSoulbeetTypography.current
    Row(
        modifier.fillMaxWidth().heightIn(min = 60.dp).padding(vertical = 8.dp).clearAndSetSemantics {},
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(numberWidth + 12.dp)) { WordToCome("1", type.monoSm) }
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            WordToCome("Greenhouse Radio", type.body)
            Facts(listOf(Fact { WordToCome("04:12", type.monoSm) }))
        }
    }
}
