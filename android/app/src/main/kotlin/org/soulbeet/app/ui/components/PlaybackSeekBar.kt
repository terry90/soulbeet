package org.soulbeet.app.ui.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Slider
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.StateFlow
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import kotlin.math.abs
import kotlin.math.roundToLong

private val ThumbSize = 14.dp

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PlaybackSeekBar(
    trackId: String?,
    deviceId: String?,
    playbackPositionMs: StateFlow<Long>,
    durationMs: Long,
    onSeekTo: (Long) -> Unit,
    bufferedPositionMs: Long = 0L,
    compact: Boolean = false,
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

    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = if (compact) 12.dp else 0.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (compact) SeekTime(elapsed.padStart(totalTime.length))
            Box(Modifier.weight(1f).height(48.dp), contentAlignment = Alignment.Center) {
                Slider(
                    value = positionMs.toFloat(),
                    enabled = enabled,
                    valueRange = 0f..range,
                    onValueChange = { if (enabled) seek(it.roundToLong().coerceIn(0L, duration)) },
                    thumb = { SoulbeetSliderThumb(if (enabled) colors.leafGlow else colors.textMuted) },
                    track = {
                        SoulbeetSliderTrack(
                            fraction = positionMs / range,
                            activeColor = colors.leafSolid,
                            inactiveColor = colors.textMuted.copy(alpha = 0.65f),
                            bufferedFraction = bufferedPositionMs / range,
                            bufferedColor = colors.leafSolid.copy(alpha = 0.38f),
                        )
                    },
                    modifier = Modifier.fillMaxWidth().semantics { stateDescription = "$elapsed / $totalTime" },
                )
                // Leave accessibility to Slider and reserve only this row for touch seeking.
                if (enabled) {
                    Box(
                        Modifier.matchParentSize()
                            .systemGestureExclusion()
                            .pointerInput(trackId, deviceId, rtl) {
                                detectSeekGestures(rtl, onPreview = { preview = it }) { fraction ->
                                    seek((fraction * latestDuration.toDouble()).roundToLong())
                                }
                            },
                    )
                }
            }
            if (compact) SeekTime(totalTime)
        }
        details(positionMs)
    }
}

private suspend fun PointerInputScope.detectSeekGestures(
    rtl: Boolean,
    onPreview: (Float?) -> Unit,
    onCommit: (Float) -> Unit,
) {
    val radius = ThumbSize.toPx() / 2f
    fun fraction(x: Float): Float {
        val span = (size.width - 2f * radius).coerceAtLeast(1f)
        val progress = ((x - radius) / span).coerceIn(0f, 1f)
        return if (rtl) 1f - progress else progress
    }

    awaitEachGesture {
        val down = awaitFirstDown()
        down.consume()
        onPreview(fraction(down.position.x))
        try {
            while (true) {
                val change = awaitPointerEvent().changes.singleOrNull() ?: break
                if (change.id != down.id || change.isConsumed) break
                change.consume()
                val value = fraction(change.position.x)
                if (!change.pressed) {
                    // Judge the whole gesture so a little vertical movement at the start is harmless.
                    val delta = change.position - down.position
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
private fun SeekTime(time: String) {
    Text(
        text = time,
        style = LocalSoulbeetTypography.current.monoXs,
        color = LocalSoulbeetColors.current.textSecondary,
        maxLines = 1,
        softWrap = false,
    )
}

@Composable
internal fun SoulbeetSliderThumb(color: Color) {
    Box(
        modifier = Modifier
            .size(ThumbSize)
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
) {
    val clamped = fraction.coerceIn(0f, 1f)
    val clampedBuffered = bufferedFraction.coerceIn(0f, 1f)
    Canvas(
        modifier = Modifier
            .fillMaxWidth()
            .height(4.dp),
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
