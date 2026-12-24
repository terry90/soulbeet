package org.soulbeet.app.ui.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollDispatcher
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.StateFlow
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import kotlin.math.abs
import kotlin.math.roundToLong

private val ThumbSize = 14.dp
internal val MiniPlayerMint = Color(0xFF65FFC5)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PlaybackSeekBar(
    trackId: String?,
    deviceId: String?,
    playbackPositionMs: StateFlow<Long>,
    durationMs: Long,
    onSeekTo: (Long) -> Unit,
    bufferedPositionMs: Long = 0L,
    miniPlayerHeightPx: Int? = null,
    miniPlayerInside: Dp = 0.dp,
    details: @Composable (Long) -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val enabled = !trackId.isNullOrBlank() && durationMs > 0L
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val liveMs by playbackPositionMs.collectAsStateWithLifecycle()
    val duration = durationMs.coerceAtLeast(0L)
    val latestDuration by rememberUpdatedState(duration)
    val seek by rememberUpdatedState(onSeekTo)
    var preview by remember(trackId, deviceId, enabled) { mutableStateOf<Float?>(null) }
    val positionMs = preview?.let { (it * duration.toDouble()).roundToLong() } ?: liveMs.coerceIn(0L, duration)
    val range = duration.coerceAtLeast(1L).toFloat()
    val totalTime = remember(duration) { FormattingUtils.formatDurationMs(duration) }
    val elapsed = remember(positionMs / 1_000L) { FormattingUtils.formatDurationMs(positionMs) }

    val compact = miniPlayerHeightPx != null
    val thumbSize = if (compact) 10.dp else ThumbSize
    val railColor = if (compact) MiniPlayerMint else colors.leafSolid
    // Include the gap below the card in the hit area, but center the line inside the visible 30 dp.
    val rail = if (compact) Modifier.offset(y = -MiniPlayerGap / 2) else Modifier
    var focused by remember { mutableStateOf(false) }
    // The line begins and ends on the margin, and only the thumb reaches over it.
    val margins = remember(compact, miniPlayerInside) {
        if (compact) Modifier.padding(horizontal = miniPlayerInside - thumbSize / 2) else Modifier.reachingOut(ThumbSize / 2)
    }
    // The lower half of the seek target lies under the times, which stand 24 dp below the line.
    Column(verticalArrangement = Arrangement.spacedBy(if (compact) 2.dp else (-18).dp)) {
        Box(
            Modifier
                .then(margins)
                .fillMaxWidth()
                .height(if (compact) 44.dp else 48.dp),
            contentAlignment = Alignment.Center,
        ) {
            Slider(
                value = positionMs.toFloat(),
                enabled = enabled,
                valueRange = 0f..range,
                onValueChange = { if (enabled) seek(it.roundToLong().coerceIn(0L, duration)) },
                thumb = {
                    if (compact) {
                        // Material places short thumbs at the top of its minimum-height slot.
                        Box(Modifier.fillMaxHeight(), contentAlignment = Alignment.Center) {
                            SoulbeetSliderThumb(
                                color = if (enabled) MiniPlayerMint else colors.textMuted,
                                modifier = rail.testTag("MiniPlayerThumb"),
                                size = thumbSize,
                            )
                        }
                    } else {
                        SoulbeetSliderThumb(if (enabled) colors.leafGlow else colors.textMuted)
                    }
                },
                track = {
                    SoulbeetSliderTrack(
                        fraction = positionMs / range,
                        activeColor = railColor,
                        inactiveColor = colors.textMuted.copy(alpha = 0.65f),
                        bufferedFraction = bufferedPositionMs / range,
                        bufferedColor = railColor.copy(alpha = 0.38f),
                        modifier = if (compact) rail.testTag("MiniPlayerRail") else Modifier.testTag("SeekRail"),
                        thickness = if (compact) 3.dp else 4.dp,
                    )
                },
                modifier = Modifier.fillMaxWidth()
                    .onFocusChanged { focused = it.isFocused }
                    .semantics { stateDescription = "$elapsed / $totalTime" },
            )
            // Leave accessibility to Slider and reserve only this row for touch seeking.
            if (enabled) {
                val scroll = remember { NestedScrollDispatcher() }
                val connection = remember { object : NestedScrollConnection {} }
                Box(
                    Modifier.matchParentSize()
                        .nestedScroll(connection, scroll)
                        .systemGestureExclusion()
                        .pointerInput(trackId, deviceId, rtl, thumbSize) {
                            detectSeekGestures(rtl, thumbSize, if (compact) null else scroll, onPreview = { preview = it }) { fraction ->
                                seek((fraction * latestDuration.toDouble()).roundToLong())
                            }
                        },
                )
            }
            if (miniPlayerHeightPx != null && enabled && (preview != null || focused)) {
                Surface(
                    modifier = Modifier.align(Alignment.BottomCenter).offset {
                        IntOffset(0, -miniPlayerHeightPx - 16.dp.roundToPx())
                    },
                    color = colors.surfaceHigh,
                    shape = SoulbeetShapes.sm,
                    shadowElevation = 4.dp,
                ) {
                    Text(
                        text = "$elapsed / $totalTime",
                        style = LocalSoulbeetTypography.current.monoXs,
                        color = colors.textPrimary,
                        maxLines = 1,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 7.dp),
                    )
                }
            }
        }
        details(positionMs)
    }
}

/** As wide as there is room and [out] more on both sides. */
internal fun Modifier.reachingOut(out: Dp): Modifier = layout { measurable, constraints ->
    val extra = out.roundToPx()
    val width = constraints.maxWidth + 2 * extra
    val placeable = measurable.measure(constraints.copy(minWidth = width, maxWidth = width))
    layout(constraints.maxWidth, placeable.height) { placeable.place(-extra, 0) }
}

private suspend fun PointerInputScope.detectSeekGestures(
    rtl: Boolean,
    thumbSize: Dp,
    scroll: NestedScrollDispatcher?,
    onPreview: (Float?) -> Unit,
    onCommit: (Float) -> Unit,
) {
    val radius = thumbSize.toPx() / 2f
    fun fraction(x: Float): Float {
        val span = (size.width - 2f * radius).coerceAtLeast(1f)
        val progress = ((x - radius) / span).coerceIn(0f, 1f)
        return if (rtl) 1f - progress else progress
    }

    awaitEachGesture {
        val down = awaitFirstDown()
        down.consume()
        // The extra area below the player accepts drags, never a stray tap towards a tab.
        val dragOnly = scroll == null && down.position.y >= size.height - MiniPlayerGap.toPx()
        if (!dragOnly) onPreview(fraction(down.position.x))
        var scrolling = false
        var seeking = false
        try {
            while (true) {
                val change = awaitPointerEvent().changes.singleOrNull() ?: break
                if (change.id != down.id || change.isConsumed) break
                change.consume()
                val delta = change.position - down.position
                if (dragOnly && abs(delta.x) <= viewConfiguration.touchSlop) {
                    if (!change.pressed) break
                    continue
                }
                // Allow some drift before a horizontal seek. A sustained vertical drag scrolls short sheets.
                if (scroll != null && !seeking) {
                    if (scrolling || (abs(delta.y) > 24.dp.toPx() && abs(delta.y) > 2 * abs(delta.x))) {
                        scrolling = true
                        onPreview(null)
                        val dy = change.position.y - change.previousPosition.y
                        // Scroll the details without starting a drag on the surrounding modal sheet.
                        scroll.dispatchPostScroll(Offset.Zero, Offset(0f, dy), NestedScrollSource.SideEffect)
                        if (!change.pressed) break
                        continue
                    }
                    seeking = abs(delta.x) > viewConfiguration.touchSlop && abs(delta.x) >= abs(delta.y)
                }
                val value = fraction(change.position.x)
                if (!change.pressed) {
                    if (delta.getDistance() <= viewConfiguration.touchSlop || abs(delta.x) >= abs(delta.y)) {
                        onCommit(value)
                    }
                    break
                }
                onPreview(value)
            }
        } finally {
            onPreview(null)
        }
    }
}

@Composable
internal fun SoulbeetSliderThumb(color: Color, modifier: Modifier = Modifier, size: Dp = ThumbSize) {
    Box(
        modifier = modifier
            .size(size)
            .clip(CircleShape)
            .background(color),
    )
}

@Composable
internal fun SoulbeetSliderTrack(
    fraction: Float,
    activeColor: Color,
    inactiveColor: Color,
    bufferedFraction: Float = 0f,
    bufferedColor: Color = Color.Unspecified,
    modifier: Modifier = Modifier,
    thickness: Dp = 4.dp,
) {
    val clamped = fraction.coerceIn(0f, 1f)
    val clampedBuffered = bufferedFraction.coerceIn(0f, 1f)
    Canvas(
        modifier = modifier
            .fillMaxWidth()
            .height(thickness),
    ) {
        val isRtl = layoutDirection == LayoutDirection.Rtl
        val y = size.height / 2f
        val stroke = size.height
        val leftX = stroke / 2f
        val rightX = (size.width - leftX).coerceAtLeast(leftX)
        val startX = if (isRtl) rightX else leftX
        val endX = if (isRtl) leftX else rightX
        val span = endX - startX
        drawLine(
            color = inactiveColor,
            start = Offset(startX, y),
            end = Offset(endX, y),
            strokeWidth = stroke,
            cap = StrokeCap.Round,
        )
        if (clampedBuffered > clamped && bufferedColor != Color.Unspecified) {
            val bufferedEnd = startX + (span * clampedBuffered)
            drawLine(
                color = bufferedColor,
                start = Offset(startX, y),
                end = Offset(bufferedEnd, y),
                strokeWidth = stroke,
                cap = StrokeCap.Round,
            )
        }
        if (clamped > 0f) {
            val activeEnd = startX + (span * clamped)
            drawLine(
                color = activeColor,
                start = Offset(startX, y),
                end = Offset(activeEnd, y),
                strokeWidth = stroke,
                cap = StrokeCap.Round,
            )
        }
    }
}
