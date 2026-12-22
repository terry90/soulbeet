package org.soulbeet.app.ui.screens

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.RangeSlider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.inset
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetTypography
import org.soulbeet.app.ui.components.MixSleeveBackdrop
import org.soulbeet.app.ui.components.MixSleeveLayout
import org.soulbeet.app.ui.components.PlayTriangle
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.mixSleeveSpecFor
import kotlin.math.roundToInt

private val CardShape = RoundedCornerShape(14.dp)
private val ChoiceShape = RoundedCornerShape(10.dp)
private val ChoiceGap = 8.dp
private val ChoiceInset = 6.dp

/** What a mood card says and does. */
internal data class Mood(
    val sleeve: String,
    val title: String,
    val hint: String,
    val selected: Boolean = false,
    val starting: Boolean = false,
    val onSelect: () -> Unit = {},
    val onPlay: () -> Unit = {},
)

private val CardGap = 12.dp
private val CardInset = 12.dp

/** The top of a card belongs to its play button. */
private val CardTop = 54.dp

/**
 * Two cards beside each other, or one below the other where a word would break. All of them are as
 * high as the longest title needs.
 */
@Composable
internal fun MoodCards(moods: List<Mood>, card: @Composable (Mood, Modifier) -> Unit) {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val style = moodCardTitleStyle()
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val titles = moods.map { it.title }
        val (columns, height) = remember(titles, maxWidth, density, style) {
            with(density) {
                val half = ((maxWidth - CardGap) / 2 - CardInset * 2).toPx()
                val longest = titles.flatMap(::unbreakablePieces).maxOfOrNull { measurer.measure(it, style).size.width } ?: 0
                val columns = if (longest <= half) 2 else 1
                val inside = if (columns == 2) half else (maxWidth - CardInset * 2).toPx()
                val room = Constraints(maxWidth = inside.toInt().coerceAtLeast(1))
                val tallest = titles.maxOfOrNull { measurer.measure(it, style, constraints = room).size.height } ?: 0
                columns to maxOf(104.dp, CardTop + tallest.toDp() + CardInset)
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(CardGap)) {
            moods.chunked(columns).forEach { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(CardGap)) {
                    row.forEach { card(it, Modifier.weight(1f).height(height)) }
                    repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

@Composable
private fun moodCardTitleStyle(): TextStyle = LocalSoulbeetTypography.current.body.copy(
    fontWeight = FontWeight.Bold,
    fontSize = if (LocalConfiguration.current.screenWidthDp < 360) 14.sp else 15.sp,
    lineHeight = 18.sp,
)

@Composable
internal fun MoodCard(mood: Mood, canStart: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val spec = remember(mood.sleeve) { mixSleeveSpecFor(mood.sleeve) }
    val selectName = stringResource(R.string.vibe_mood_select_preset, mood.title)
    val playName = stringResource(R.string.vibe_mood_play_title, mood.title)
    val place = remember { PressPlace() }
    Box(
        modifier
            .clip(CardShape)
            .border(1.dp, spec.borderColor, CardShape)
            .testTag("MoodCard"),
    ) {
        MixSleeveBackdrop(slug = mood.sleeve, layout = MixSleeveLayout.WIDE, modifier = Modifier.fillMaxSize())
        Box(
            Modifier
                .fillMaxSize()
                .background(
                    Brush.verticalGradient(
                        0f to Color(0x000B0414), 0.45f to Color(0x1F0B0414), 1f to Color(0xC70B0414),
                    ),
                )
                .clickable(role = Role.Button, onClick = mood.onSelect)
                .semantics {
                    contentDescription = "$selectName. ${mood.hint}"
                    selected = mood.selected
                },
        )
        if (mood.selected) {
            Box(Modifier.fillMaxSize().border(3.dp, colors.accentText, CardShape))
            Box(
                Modifier.padding(12.dp).size(24.dp).background(colors.accentText, CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Filled.Check, contentDescription = null, tint = colors.canvas, modifier = Modifier.size(14.dp))
            }
        }
        Box(Modifier.align(Alignment.BottomStart).padding(CardInset).clearAndSetSemantics {}) {
            Text(mood.title, style = moodCardTitleStyle(), color = colors.textPrimary)
        }
        Box(
            Modifier
                .align(Alignment.TopEnd)
                .padding(6.dp)
                .size(48.dp)
                .clip(CircleShape)
                .clickable(enabled = canStart, role = Role.Button) { if (place.press()) mood.onPlay() }
                .semantics { contentDescription = playName },
            contentAlignment = Alignment.Center,
        ) {
            Box(Modifier.size(36.dp).background(Color(0x8C000000), CircleShape), contentAlignment = Alignment.Center) {
                if (mood.starting) {
                    CircularProgressIndicator(color = Color.White, strokeWidth = 2.dp, modifier = Modifier.size(16.dp))
                } else {
                    Icon(
                        PlayTriangle,
                        contentDescription = null,
                        tint = if (canStart) Color.White else Color.White.copy(alpha = 0.5f),
                        // The weight of a triangle lies left of its middle.
                        modifier = Modifier.offset(x = 1.5.dp).size(18.dp),
                    )
                }
            }
        }
    }
}

internal enum class RangeArt {
    /** Bars that grow. */
    ENERGY,

    /** Lines that move closer together. */
    PACE,
}

private fun DrawScope.drawRangeArt(art: RangeArt, color: Color) {
    val unit = 1.dp.toPx()
    when (art) {
        RangeArt.ENERGY -> repeat(40) { bar ->
            val column = size.width / 40
            val height = (9f + bar * 0.62f + floatArrayOf(0f, 2f, 1f, 3f)[bar % 4]) * unit
            drawRect(color, Offset((bar + 0.18f) * column, size.height - height), Size(column * 0.64f, height))
        }
        RangeArt.PACE -> repeat(35) { line ->
            val step = line / 34f
            val x = (0.4f + 99.2f * (step - 0.4f * step * step) / 0.6f) / 100f * size.width
            drawLine(color, Offset(x, 4 * unit), Offset(x, 32 * unit), strokeWidth = 2 * unit)
        }
    }
}

/** What the listener hears about one handle. */
internal data class RangeEnd(val name: String, val value: String)

/** A range with two handles over a drawing. The ends stay [leastApart] apart. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MoodRange(
    title: String,
    value: String,
    isSet: Boolean,
    art: RangeArt,
    bounds: IntRange,
    low: Int,
    high: Int,
    leastApart: Int,
    ends: Pair<RangeEnd, RangeEnd>,
    words: Pair<String, String>,
    onChange: (low: Int, high: Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(modifier.testTag("MoodRange_$art")) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 20.dp).semantics(mergeDescendants = true) {},
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(title, style = type.rowTitle(), color = colors.textPrimary, modifier = Modifier.alignByBaseline())
            RowValue(value, isSet, Modifier.weight(1f).alignByBaseline())
        }
        val span = (bounds.last - bounds.first).toFloat()
        val from = (low - bounds.first) / span
        val to = (high - bounds.first) / span
        RangeSlider(
            value = low.toFloat()..high.toFloat(),
            onValueChange = { range ->
                val start = range.start.roundToInt()
                val end = range.endInclusive.roundToInt()
                if (start != low) {
                    onChange(start.coerceIn(bounds.first, (high - leastApart).coerceAtLeast(bounds.first)), high)
                } else if (end != high) {
                    onChange(low, end.coerceIn((low + leastApart).coerceAtMost(bounds.last), bounds.last))
                }
            },
            valueRange = bounds.first.toFloat()..bounds.last.toFloat(),
            startThumb = { RangeHandle(ends.first, colors.textPrimary) },
            endThumb = { RangeHandle(ends.second, colors.textPrimary) },
            track = {
                // The travel ends 3 before the lines of the card, the drawing runs from line to line.
                Canvas(Modifier.fillMaxWidth().height(36.dp)) {
                    val reach = 3.dp.toPx()
                    inset(left = -reach, top = 0f, right = -reach, bottom = 0f) {
                        drawRangeArt(art, colors.borderStrong)
                        val travel = size.width - 2 * reach
                        clipRect(left = reach + from * travel, right = reach + to * travel) {
                            drawRangeArt(art, colors.accentText)
                        }
                    }
                }
            },
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 6.dp, bottom = 2.dp)
                .heightIn(min = 48.dp)
                .semantics { contentDescription = title; stateDescription = value },
        )
        Row(
            Modifier.fillMaxWidth().heightIn(min = 16.dp).clearAndSetSemantics {},
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            val style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 16.sp)
            Text(words.first, style = style, color = colors.textMuted)
            Text(words.second, style = style, color = colors.textMuted)
        }
    }
}

@Composable
private fun RangeHandle(end: RangeEnd, color: Color) {
    Canvas(
        Modifier.size(width = 6.dp, height = 46.dp).semantics {
            contentDescription = end.name
            stateDescription = end.value
        },
    ) {
        drawRoundRect(color, cornerRadius = CornerRadius(3.dp.toPx()))
    }
}

private fun SoulbeetTypography.rowTitle(): TextStyle =
    body.copy(fontWeight = FontWeight.SemiBold, lineHeight = 20.sp)

@Composable
private fun RowValue(value: String, isSet: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    Text(
        text = value,
        style = LocalSoulbeetTypography.current.body.copy(
            fontSize = 14.sp,
            lineHeight = 20.sp,
            fontWeight = if (isSet) FontWeight.SemiBold else FontWeight.Normal,
            textAlign = TextAlign.End,
        ),
        color = if (isSet) colors.accentText else colors.textMuted,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier,
    )
}

/** A row that opens its choices in place. [onHeight] tells how much room they take. */
@Composable
internal fun MoodRowSection(
    tag: String,
    title: String,
    value: String,
    isSet: Boolean,
    open: Boolean,
    onToggle: () -> Unit,
    onHeight: (Int) -> Unit,
    chosenOf: String? = null,
    choices: @Composable () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = 56.dp)
                .clickable(role = Role.Button, onClick = onToggle)
                .semantics {
                    val toggled = { onToggle(); true }
                    if (open) collapse(action = toggled) else expand(action = toggled)
                }
                .testTag("MoodRow_$tag"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, style = type.rowTitle(), color = colors.textPrimary)
            RowValue(chosenOf?.takeIf { open } ?: value, isSet, Modifier.weight(1f).padding(start = 8.dp).offset(x = 2.dp))
            // The arrow is 10 of its 20 wide. It ends on the line, 8 after the value.
            Icon(
                imageVector = if (open) Icons.Filled.KeyboardArrowUp else Icons.Filled.KeyboardArrowDown,
                contentDescription = null,
                tint = colors.textMuted,
                modifier = Modifier.offset(x = 5.dp).size(20.dp),
            )
        }
        if (open) {
            Box(Modifier.fillMaxWidth().onSizeChanged { onHeight(it.height) }.padding(top = 4.dp, bottom = 14.dp)) {
                choices()
            }
        }
    }
}

/** What one choice shows. */
internal data class MoodChoice(
    val label: String,
    val chosen: Boolean,
    val enabled: Boolean = true,
    val count: Int? = null,
    val note: String? = null,
    val onChoose: () -> Unit,
)

/** Pieces of a word that stay whole when it breaks over two lines. */
internal fun unbreakablePieces(word: String): List<String> =
    word.split(' ', '\u00a0', '\u00ad').flatMap { it.split(Regex("(?<=-)")) }.filter { it.isNotEmpty() }

/** As many equal columns as keep a choice of [cell] whole in [width]. */
internal fun choiceColumns(width: Float, cell: Float, gap: Float, most: Int): Int =
    ((width + gap) / (cell + gap)).toInt().coerceIn(1, most)

/** Equal cells, so every column has one line for its words. With [whole] no label takes two lines. */
@Composable
internal fun MoodChoices(choices: List<MoodChoice>, most: Int = Int.MAX_VALUE, whole: Boolean = false) {
    val type = LocalSoulbeetTypography.current
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val bold = type.choice(true)
    val cell = remember(choices.map { it.label to it.count }, density, bold, whole) {
        choices.maxOfOrNull { choice ->
            val pieces = if (whole) listOf(choice.label) else unbreakablePieces(choice.label)
            val word = pieces.maxOfOrNull { measurer.measure(it, bold).size.width } ?: 0
            val count = choice.count?.let { measurer.measure(it.toString(), type.count()).size.width }
            with(density) { word + 41.dp.toPx() + (count?.plus(8.dp.toPx()) ?: 0f) }
        } ?: 0f
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val columns = with(density) { choiceColumns(maxWidth.toPx(), cell, ChoiceGap.toPx(), most) }
        val textRoom = with(density) { ((maxWidth + ChoiceGap) / columns - ChoiceGap - 40.dp).roundToPx().coerceAtLeast(1) }
        val noteStyle = type.note()
        // One choice that needs another line gives every cell that height.
        val tallest = remember(choices.map { it.label to it.note }, textRoom, bold, noteStyle) {
            val room = Constraints(maxWidth = textRoom)
            choices.filter { it.note != null }.maxOfOrNull { choice ->
                measurer.measure(choice.label, bold, constraints = room).size.height +
                    measurer.measure(choice.note.orEmpty(), noteStyle, constraints = room).size.height
            }
        }
        val cellHeight = tallest?.let { with(density) { it.toDp() } + ChoiceInset * 2 } ?: 0.dp
        Column(verticalArrangement = Arrangement.spacedBy(ChoiceGap)) {
            choices.chunked(columns).forEach { row ->
                Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(ChoiceGap)) {
                    row.forEach { choice ->
                        StudioFilterChip(
                            label = choice.label,
                            selected = choice.chosen,
                            onClick = choice.onChoose,
                            modifier = Modifier.weight(1f).fillMaxHeight().heightIn(min = cellHeight),
                            countText = choice.count?.toString(),
                            note = choice.note,
                            enabled = choice.enabled,
                        )
                    }
                    repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

private fun SoulbeetTypography.choice(chosen: Boolean): TextStyle = body.copy(
    fontSize = 14.sp,
    lineHeight = 18.sp,
    fontWeight = if (chosen) FontWeight.SemiBold else FontWeight.Medium,
)

private fun SoulbeetTypography.note(): TextStyle = bodySm.copy(fontSize = 12.sp, lineHeight = 16.sp)

private fun SoulbeetTypography.count(): TextStyle =
    monoSm.copy(fontWeight = FontWeight.Normal, letterSpacing = 0.sp)

/** One choice. The check has a fixed place and the bold word its room, so choosing moves nothing. */
@Composable
internal fun StudioFilterChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    countText: String? = null,
    note: String? = null,
    leadingDotColor: Color? = null,
    enabled: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val ink = if (selected) Color.White else colors.textSecondary
    Surface(
        selected = selected,
        onClick = onClick,
        enabled = enabled,
        color = if (selected) colors.accentSolid else colors.surfaceHigh,
        shape = ChoiceShape,
        modifier = modifier.alpha(if (enabled || selected) 1f else 0.45f),
    ) {
        Row(
            Modifier
                .heightIn(min = if (note != null) 56.dp else 48.dp)
                .padding(horizontal = 10.dp, vertical = ChoiceInset),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(Modifier.weight(1f, fill = false), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(14.dp), contentAlignment = Alignment.Center) {
                    when {
                        selected -> Icon(Icons.Filled.Check, contentDescription = null, tint = ink)
                        leadingDotColor != null -> Box(Modifier.size(10.dp).background(leadingDotColor, CircleShape))
                    }
                }
                Column(Modifier.padding(start = 6.dp)) {
                    Box {
                        Text(label, style = type.choice(true), modifier = Modifier.alpha(0f).clearAndSetSemantics {})
                        Text(label, style = type.choice(selected), color = ink)
                    }
                    if (note != null) {
                        Text(
                            note,
                            style = type.note(),
                            color = if (selected) Color.White.copy(alpha = 0.9f) else colors.textMuted,
                        )
                    }
                }
            }
            if (!countText.isNullOrBlank()) {
                Text(countText, style = type.count(), color = ink, maxLines = 1, modifier = Modifier.padding(start = 8.dp))
            }
        }
    }
}
