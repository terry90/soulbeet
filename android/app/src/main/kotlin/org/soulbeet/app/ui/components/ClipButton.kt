package org.soulbeet.app.ui.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListLayoutInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import org.soulbeet.app.Clips
import org.soulbeet.app.ClipsUi
import org.soulbeet.app.LiveClip
import org.soulbeet.app.R
import org.soulbeet.app.RowClip
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.core.FfiClipPhase
import org.soulbeet.core.FfiRowClip

/** The previews of songs outside the library. Null where nobody offers them. */
internal val LocalClips = staticCompositionLocalOf<Clips?> { null }

/** One of the views with previews, by the [id] that [Clips] knows. */
internal data class ClipView(val clips: Clips, val id: Long)

/**
 * The previews for the rows of [list]. [songs] are those the library does not have, by the key of
 * their row.
 */
@Composable
internal fun rememberClipView(
    view: Long,
    /** What was searched for. */
    words: String?,
    isSettled: Boolean,
    songs: Map<Any, String>,
    list: LazyListState,
): ClipView? {
    val clips = LocalClips.current ?: return null
    val shown by rememberUpdatedState(songs)
    LaunchedEffect(clips, view, words, isSettled, songs) { clips.list(view, words, isSettled, songs.values.toSet()) }
    LaunchedEffect(clips, view, list) {
        snapshotFlow { list.layoutInfo.keysInSight().mapNotNull(shown::get) }.collect { clips.see(view, it) }
    }
    return remember(clips, view) { ClipView(clips, view) }
}

/** What the player at the end of the page hides is not in sight. */
private fun LazyListLayoutInfo.keysInSight(): List<Any> = visibleItemsInfo
    .filter { it.offset + it.size > 0 && it.offset < viewportEndOffset - afterContentPadding }
    .map { it.key }

/**
 * The place of the preview in the row of a song. It is as wide in every state, and stays empty for
 * a song that is here already.
 */
@Composable
internal fun ClipPlace(view: ClipView?, key: String?, title: String, isHere: Boolean) {
    when {
        view == null -> Spacer(Modifier.width(8.dp))
        isHere -> Spacer(Modifier.width(ClipWidth))
        else -> ClipButton(view, key, title)
    }
}

private data class Shown(val row: RowClip, val live: LiveClip?)

private fun ClipsUi.of(view: Long, key: String?) = Shown(
    row = key?.let { rows[view]?.get(it) } ?: RowClip(if (key == null) FfiRowClip.NONE else FfiRowClip.WAITING, null),
    live = live?.takeIf { it.key == key },
)

/** What the row of a song says from the tap until its preview is over, when that is from another edition. */
@Composable
internal fun clipNotice(view: ClipView?, key: String?): String? {
    if (view == null) return null
    val live by remember(view, key) { view.clips.ui.map { it.of(view.id, key).live }.distinctUntilChanged() }
        .collectAsStateWithLifecycle(view.clips.ui.value.of(view.id, key).live)
    return live?.otherEdition?.let { stringResource(R.string.clip_other_edition, it) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ClipButton(view: ClipView, key: String?, title: String) {
    val colors = LocalSoulbeetColors.current
    val isStill = rememberIsReducedMotionEnabled()
    val clip by remember(view, key) { view.clips.ui.map { it.of(view.id, key) }.distinctUntilChanged() }
        .collectAsStateWithLifecycle(view.clips.ui.value.of(view.id, key))
    val live = clip.live
    val isReady = live != null || clip.row.state == FfiRowClip.READY
    val name = stringResource(
        when {
            live != null -> R.string.clip_stop
            clip.row.state == FfiRowClip.NONE -> R.string.clip_none
            else -> R.string.clip_play
        },
        title,
    )
    val otherEdition = (if (live != null) live.otherEdition else clip.row.otherEdition)
        ?.let { stringResource(R.string.clip_other_edition, it) }
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(name) } },
        state = rememberTooltipState(),
        // As high as the slot beside it, so the row is as high as without it.
        modifier = Modifier.reachesOver(vertical = 2.dp),
    ) {
        IconButton(
            // It takes the press also when it has nothing to play, so that the row does not open.
            onClick = { if (isReady && key != null) view.clips.tap(view.id, key) },
            modifier = Modifier
                .width(ClipWidth)
                .height(48.dp)
                .alpha(if (isReady) 1f else 0.4f)
                .semantics {
                    contentDescription = name
                    otherEdition?.let { stateDescription = it }
                    if (!isReady) disabled()
                },
        ) {
            Box(Modifier.size(28.dp), contentAlignment = Alignment.Center) {
                val isBusy = live?.phase == FfiClipPhase.BUSY && !isStill
                val track = if (isReady) colors.textMuted else colors.textSecondary
                Canvas(Modifier.matchParentSize()) {
                    drawCircle(track, radius = (size.minDimension - RingWidth.toPx()) / 2, style = Stroke(1.dp.toPx()))
                }
                if (isBusy) {
                    CircularProgressIndicator(color = colors.leafText, strokeWidth = RingWidth, modifier = Modifier.matchParentSize())
                }
                if (live?.sinceMs != null) ClipRing(live, view.clips, isStill, Modifier.matchParentSize())
                Icon(
                    imageVector = if (live != null) Icons.Filled.Stop else Icons.Filled.PlayArrow,
                    contentDescription = null,
                    tint = if (live != null) colors.textPrimary else colors.textSecondary,
                    modifier = Modifier.size(16.dp),
                )
            }
        }
    }
}

/** How much of the preview was heard. With reduced motion it is whole and still. */
@Composable
private fun ClipRing(live: LiveClip, clips: Clips, isStill: Boolean, modifier: Modifier) {
    val color = LocalSoulbeetColors.current.leafText
    fun heard() = ((clips.now - (live.sinceMs ?: clips.now)).toFloat() / live.lengthMs.coerceAtLeast(1)).coerceIn(0f, 1f)
    var part by remember(live, isStill) { mutableFloatStateOf(if (isStill) 1f else heard()) }
    if (!isStill) {
        LaunchedEffect(live) {
            while (true) {
                part = heard()
                delay(100)
            }
        }
    }
    Canvas(modifier) {
        val width = RingWidth.toPx()
        drawArc(
            color = color,
            startAngle = -90f,
            sweepAngle = 360f * part,
            useCenter = false,
            topLeft = Offset(width / 2, width / 2),
            size = Size(size.width - width, size.height - width),
            style = Stroke(width, cap = StrokeCap.Round),
        )
    }
}

private val ClipWidth = 44.dp
private val RingWidth = 2.dp
