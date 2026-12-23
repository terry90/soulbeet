package org.soulbeet.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes

/** One song without the room before the next. */
internal val SongHeight = 60.dp

/** Between two songs, in every list. */
internal val SongGap = 4.dp

/** How far the surface of a song reaches past the page margin, so its cover and dots stand on it. */
internal val SongReach = 12.dp

/**
 * Places a song in a list that leaves [gap] between its items. The songs stand [SongGap] apart, and
 * the [last] one leaves the gap of the list below it.
 */
internal fun Modifier.songRow(gap: Dp, last: Boolean): Modifier = layout { measurable, constraints ->
    val reach = SongReach.roundToPx()
    val placeable = measurable.measure(constraints.offset(horizontal = 2 * reach))
    val closer = if (last) 0 else (gap - SongGap).roundToPx()
    layout(placeable.width - 2 * reach, placeable.height - closer) { placeable.placeRelative(-reach, 0) }
}

/** Holds the room of [songs] while they load, so the sheet and its buttons stay where they are. */
fun Modifier.roomForSongs(songs: Int): Modifier =
    heightIn(min = ((SongHeight + SongGap) * songs - SongGap).coerceAtLeast(0.dp))

/** The place of a song that is not there yet. */
@Composable
internal fun LoadingSongRow(modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(SongHeight)
            .padding(horizontal = SongReach, vertical = 8.dp)
            .clearAndSetSemantics {},
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(44.dp).background(colors.surfaceHigh, SoulbeetShapes.xs))
        Spacer(Modifier.width(12.dp))
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.size(180.dp, 12.dp).background(colors.surfaceHigh, SoulbeetShapes.xs))
            Box(Modifier.size(120.dp, 10.dp).background(colors.surfaceHigh, SoulbeetShapes.xs))
        }
    }
}
