package org.soulbeet.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.ui.screens.measured
import org.soulbeet.app.ui.screens.pickText

internal class Segment(
    val word: String,
    val isChosen: Boolean,
    val icon: ImageVector? = null,
    val onClick: () -> Unit,
)

private val TrackShape = RoundedCornerShape(12.dp)
private val ThumbShape = RoundedCornerShape(8.dp)

/** One choice of a few, as equal parts of a bar. They stand below each other where a word would break. */
@Composable
internal fun Segments(segments: List<Segment>, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val widest = segments.maxOf { segment ->
        val word = segment.word.split(' ').maxOf { measured(it, SegmentText()) }
        word + 24.dp + if (segment.icon == null) 0.dp else 24.dp
    }
    BoxWithConstraints(modifier) {
        val track = Modifier
            .fillMaxWidth()
            .background(colors.sunken, TrackShape)
            .border(1.dp, colors.borderSubtle, TrackShape)
            .selectableGroup()
        if (widest * segments.size > maxWidth) {
            Column(track) { segments.forEach { Part(it, Modifier.fillMaxWidth()) } }
        } else {
            Row(track.height(IntrinsicSize.Min)) { segments.forEach { Part(it, Modifier.weight(1f).fillMaxHeight()) } }
        }
    }
}

@Composable
private fun SegmentText() = pickText(14, 18f, FontWeight.Medium)

@Composable
private fun Part(segment: Segment, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val color = if (segment.isChosen) colors.textPrimary else colors.textSecondary
    val thumb = if (segment.isChosen) {
        Modifier.background(colors.surfaceHighest, ThumbShape).border(1.dp, colors.borderDefault, ThumbShape)
    } else {
        Modifier
    }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        modifier = modifier
            .clip(TrackShape)
            .selectable(segment.isChosen, role = Role.RadioButton, onClick = segment.onClick)
            .heightIn(min = 48.dp)
            .padding(4.dp)
            .then(thumb)
            .padding(horizontal = 8.dp),
    ) {
        segment.icon?.let { Icon(it, contentDescription = null, tint = color, modifier = Modifier.size(16.dp)) }
        Text(segment.word, Modifier.weight(1f, fill = false), color, style = SegmentText())
    }
}
