package org.soulbeet.app.ui.screens

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DragIndicator
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.media.ENDLESS_FEEL_ADVENTUROUS
import org.soulbeet.media.ENDLESS_FEEL_BALANCED
import org.soulbeet.media.ENDLESS_FEEL_TIGHT
import org.soulbeet.media.waitsForDecision

private val RowInset = 12.dp

/** The cover of the playing song, and the number or handle of the others: every title starts after it. */
private val LeadSize = 44.dp

@Composable
internal fun PlayingCard(
    row: QueueRow,
    artAuthority: String,
    isPlaying: Boolean,
    canRemove: Boolean,
    onPlay: () -> Unit,
    onRemove: () -> Unit,
    modifier: Modifier = Modifier,
    body: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val track = row.entry.track
    val nowPlaying = stringResource(R.string.player_now_playing)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .semantics { stateDescription = nowPlaying }
            .clip(SoulbeetShapes.md)
            .background(colors.surfaceLow)
            .then(body)
            .clickable(onClick = onPlay)
            .heightIn(min = 68.dp)
            .padding(RowInset),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TrackArtwork(
            coverArtId = track.coverArtId,
            artAuthority = artAuthority,
            fallbackTitle = track.title,
            size = LeadSize,
            shape = SoulbeetShapes.xs,
        )
        SongName(row, isPlaying = true, isOffline = false, modifier = Modifier.weight(1f))
        Box(Modifier.width(16.dp), contentAlignment = Alignment.Center) {
            if (isPlaying) {
                PlayingBars()
            } else {
                Icon(Icons.Filled.PlayArrow, null, Modifier.size(14.dp), tint = colors.leafText)
            }
        }
        Spacer(Modifier.width(8.dp))
        LengthOrRemove(row, canRemove, onRemove)
    }
}

/** A song of the queue. [handle] and [remove] go to its two buttons. */
@Composable
internal fun QueueSongRow(
    row: QueueRow,
    showHandle: Boolean,
    canRemove: Boolean,
    isOffline: Boolean,
    modifier: Modifier = Modifier,
    onPlay: () -> Unit = {},
    onHandle: () -> Unit = {},
    onRemove: () -> Unit = {},
    body: Modifier = Modifier,
    handle: Modifier = Modifier,
    remove: Modifier = Modifier,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .then(body)
            .clickable(onClick = onPlay)
            .heightIn(min = 60.dp)
            .padding(horizontal = RowInset, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Lead(row, showHandle, onHandle, handle)
        SongName(row, isPlaying = false, isOffline = isOffline, modifier = Modifier.weight(1f))
        LengthOrRemove(row, canRemove, onRemove, remove)
    }
}

@Composable
private fun Lead(row: QueueRow, showHandle: Boolean, onHandle: () -> Unit, handle: Modifier) {
    val colors = LocalSoulbeetColors.current
    Box(Modifier.width(LeadSize), contentAlignment = Alignment.Center) {
        if (showHandle) {
            IconButton(
                onClick = onHandle,
                modifier = Modifier
                    .reachesOver(start = 2.dp, end = 2.dp, vertical = 0.dp)
                    .size(48.dp)
                    .then(handle),
            ) {
                Icon(
                    imageVector = Icons.Filled.DragIndicator,
                    contentDescription = stringResource(R.string.player_move_song, row.entry.track.title),
                    tint = colors.textSecondary,
                    modifier = Modifier.size(20.dp),
                )
            }
        } else {
            Text(
                text = "${row.at + 1}",
                style = LocalSoulbeetTypography.current.monoSm,
                color = colors.textMuted,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SongName(row: QueueRow, isPlaying: Boolean, isOffline: Boolean, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val track = row.entry.track
    val reason = row.entry.reasonLabel?.trim()?.takeIf { row.entry.isEndless && it.isNotEmpty() }
    Column(modifier.padding(horizontal = RowInset)) {
        Text(
            text = track.title,
            style = type.body.copy(
                lineHeight = 20.sp,
                fontWeight = if (isPlaying) FontWeight.SemiBold else FontWeight.Medium,
            ),
            color = if (isPlaying) colors.leafText else colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = track.artistName,
                style = type.bodySm,
                color = colors.textSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            if (isOffline && !track.waitsForDecision) {
                val available = stringResource(R.string.player_available_offline)
                Box(
                    Modifier
                        .padding(start = 6.dp)
                        .size(6.dp)
                        .background(colors.leafGlow, CircleShape)
                        .semantics { contentDescription = available },
                )
            }
        }
        if (track.waitsForDecision || reason != null) {
            FlowRow(
                modifier = Modifier.padding(top = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (track.waitsForDecision) {
                    Cue(stringResource(R.string.player_disc_badge), type.monoXs, colors.accentSurface, colors.accentText)
                }
                if (reason != null) {
                    Cue(reason, type.bodySm.copy(fontSize = 11.sp, lineHeight = 14.sp), colors.surfaceHighest, colors.textSecondary)
                }
            }
        }
    }
}

@Composable
private fun Cue(text: String, style: TextStyle, background: Color, color: Color) {
    Text(
        text = text,
        style = style,
        color = color,
        modifier = Modifier
            .background(background, SoulbeetShapes.xs)
            .padding(horizontal = 6.dp, vertical = 2.dp)
            // The font of DISC is lower than that of the reason.
            .heightIn(min = with(LocalDensity.current) { 14.sp.toDp() })
            .wrapContentHeight(),
    )
}

/** The length keeps its place while the minus stands in for it, so the title does not move. */
@Composable
private fun LengthOrRemove(row: QueueRow, canRemove: Boolean, onRemove: () -> Unit, remove: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val track = row.entry.track
    Box(Modifier.widthIn(min = 40.dp), contentAlignment = Alignment.CenterEnd) {
        Text(
            text = track.durationSecs?.takeIf { it > 0 }?.let { FormattingUtils.formatDurationSecs(it) }.orEmpty(),
            style = LocalSoulbeetTypography.current.monoSm,
            color = colors.textMuted,
            maxLines = 1,
            softWrap = false,
            modifier = if (canRemove) Modifier.alpha(0f).clearAndSetSemantics {} else Modifier,
        )
        if (canRemove) {
            IconButton(
                onClick = onRemove,
                // The ink of the minus ends where the lengths end.
                modifier = Modifier
                    .reachesOver(start = 0.dp, end = 18.dp, vertical = 2.dp)
                    .size(48.dp)
                    .then(remove),
            ) {
                Icon(
                    imageVector = Icons.Filled.Remove,
                    contentDescription = stringResource(R.string.player_remove_track_from_queue_aria, track.title),
                    tint = colors.crimsonText,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}

@Composable
internal fun PlayingBars(
    color: Color = LocalSoulbeetColors.current.leafGlow,
    /** Nothing can be heard. */
    still: Boolean = false,
) {
    val heights: List<() -> Float> = if (still) {
        listOf(0.45f, 1f, 0.7f).map { height -> { height } }
    } else {
        val beat = rememberInfiniteTransition(label = "playingBars")
        listOf(0, 180, 360).map { delay ->
            val height = beat.animateFloat(
                initialValue = 1f,
                targetValue = 0.35f,
                animationSpec = infiniteRepeatable(
                    animation = tween(durationMillis = 520, delayMillis = delay, easing = LinearEasing),
                    repeatMode = RepeatMode.Reverse,
                ),
                label = "playingBar",
            );
            { height.value }
        }
    }
    Canvas(Modifier.size(width = 13.dp, height = 14.dp)) {
        val bar = 3.dp.toPx()
        heights.forEachIndexed { index, height ->
            val tall = size.height * height()
            drawRoundRect(
                color = color,
                topLeft = Offset(index * 5.dp.toPx(), size.height - tall),
                size = Size(bar, tall),
                cornerRadius = CornerRadius(bar / 2),
            )
        }
    }
}

/** Endless and its style, which another device keeps to itself. */
@Composable
internal fun EndlessPart(
    enabled: Boolean,
    feel: String,
    isFinding: Boolean,
    isPaused: Boolean,
    isRemote: Boolean,
    actions: QueueActions,
    onSwitch: (on: Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var stylesOpen by rememberSaveable { mutableStateOf(false) }
    val open = stylesOpen && !isRemote
    val (status, whole) = when {
        isPaused -> stringResource(R.string.player_endless_paused_short) to stringResource(R.string.player_endless_paused_repeat)
        isFinding -> stringResource(R.string.player_endless_finding_short) to stringResource(R.string.player_endless_finding)
        isRemote -> null to null
        else -> (endlessFeels().toMap()[feel] ?: stringResource(R.string.android_endless_feel_balanced)) to null
    }

    Column(modifier.fillMaxWidth()) {
        HorizontalDivider(color = colors.borderSubtle)
        Row(
            modifier = Modifier.padding(top = 12.dp).heightIn(min = 60.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val toggleStyles = { stylesOpen = !stylesOpen }
            Row(
                modifier = Modifier
                    .weight(1f)
                    .then(
                        if (isRemote) {
                            Modifier
                        } else {
                            Modifier
                                .clip(SoulbeetShapes.sm)
                                .clickable(role = Role.Button, onClick = toggleStyles)
                                .semantics {
                                    if (open) collapse { toggleStyles(); true } else expand { toggleStyles(); true }
                                }
                        },
                    )
                    .heightIn(min = 60.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.player_endless_label),
                        style = type.body.copy(lineHeight = 20.sp, fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                    )
                    if (status != null) {
                        Text(
                            text = status,
                            style = type.bodySm,
                            color = colors.textSecondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.semantics { if (whole != null) contentDescription = whole },
                        )
                    }
                }
                if (!isRemote) {
                    Icon(
                        imageVector = Icons.Filled.ExpandMore,
                        contentDescription = null,
                        tint = colors.textMuted,
                        modifier = Modifier.padding(start = 12.dp).size(20.dp).rotate(if (open) 180f else 0f),
                    )
                }
            }
            Spacer(Modifier.width(12.dp))
            val switchName = stringResource(R.string.player_endless_toggle_aria)
            Switch(
                checked = enabled,
                onCheckedChange = onSwitch,
                modifier = Modifier.semantics { contentDescription = switchName },
                colors = SwitchDefaults.colors(
                    checkedThumbColor = colors.leafInk,
                    checkedTrackColor = colors.leafSolid,
                    uncheckedThumbColor = colors.textMuted,
                    uncheckedTrackColor = colors.surface,
                ),
            )
        }
        if (open) {
            EndlessFeelSelector(feel = feel, onSelectFeel = actions.onSetEndlessFeel)
            val canRefresh = enabled && !isPaused
            val isRefreshing = canRefresh && isFinding
            Row(
                modifier = Modifier
                    .align(Alignment.CenterHorizontally)
                    .padding(vertical = 8.dp)
                    .clip(SoulbeetShapes.sm)
                    .clickable(enabled = canRefresh, role = Role.Button) { if (!isRefreshing) actions.onRefreshEndless() }
                    .alpha(if (canRefresh) 1f else 0.4f)
                    .heightIn(min = 48.dp)
                    .padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (isRefreshing) {
                    CircularProgressIndicator(Modifier.size(16.dp), colors.textSecondary, strokeWidth = 2.dp)
                } else {
                    Icon(Icons.Filled.Refresh, null, Modifier.size(16.dp), tint = colors.textSecondary)
                }
                Text(
                    text = stringResource(R.string.player_refresh_songs),
                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                    color = colors.textSecondary,
                )
            }
        }
    }
}

@Composable
private fun endlessFeels(): List<Pair<String, String>> = listOf(
    ENDLESS_FEEL_TIGHT to stringResource(R.string.android_endless_feel_tight),
    ENDLESS_FEEL_BALANCED to stringResource(R.string.android_endless_feel_balanced),
    ENDLESS_FEEL_ADVENTUROUS to stringResource(R.string.android_endless_feel_adventurous),
)

@Composable
internal fun EndlessFeelSelector(
    feel: String,
    onSelectFeel: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val largeText = LocalDensity.current.fontScale >= 1.12f
    val style = type.bodySm.copy(fontWeight = FontWeight.Medium).let {
        if (largeText) it.copy(fontSize = 11.sp, lineHeight = 14.sp) else it
    }
    Surface(color = colors.surfaceLow, shape = SoulbeetShapes.sm, modifier = modifier.fillMaxWidth()) {
        SharedWidthRow(Modifier.selectableGroup().padding(4.dp)) {
            endlessFeels().forEach { (key, label) ->
                val selected = feel == key
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .clip(SoulbeetShapes.xs)
                        .background(if (selected) colors.surfaceHighest else Color.Transparent)
                        .selectable(selected, role = Role.RadioButton) { if (!selected) onSelectFeel(key) }
                        .heightIn(min = 40.dp)
                        .padding(horizontal = 4.dp, vertical = 6.dp),
                ) {
                    Text(
                        text = label,
                        style = style,
                        color = if (selected) colors.textPrimary else colors.textSecondary,
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }
    }
}

/** Every cell gets the width of its words and an equal share of what is left. */
@Composable
private fun SharedWidthRow(modifier: Modifier, content: @Composable () -> Unit) {
    Layout(content, modifier) { cells, constraints ->
        val gap = 4.dp.roundToPx()
        val room = constraints.maxWidth - gap * (cells.size - 1)
        val words = cells.map { it.maxIntrinsicWidth(Constraints.Infinity) }
        val spare = room - words.sum()
        val widths = words.map { if (spare >= 0) it + spare / cells.size else room * it / words.sum() }
        val height = cells.zip(widths).maxOf { (cell, width) -> cell.maxIntrinsicHeight(width) }
        val placed = cells.zip(widths).map { (cell, width) -> cell.measure(Constraints.fixed(width, height)) }
        layout(constraints.maxWidth, height) {
            var x = 0
            placed.forEach {
                it.placeRelative(x, 0)
                x += it.width + gap
            }
        }
    }
}
