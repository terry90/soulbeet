package org.soulbeet.app.tv

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.progressSemantics
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.media3.common.Player
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.core.FfiTrack

internal fun AppUiState.tvNextTrack(): FfiTrack? {
    val index = playback.currentIndex
    val ids = playback.queueTrackIds
    if (index !in ids.indices || ids[index] != playback.currentTrackId) return null
    val order = playback.shuffleOrder.takeIf { shuffleEnabled }
    if (order != null && order.size != ids.size) return null
    val current = order?.indexOf(index) ?: index
    if (current < 0) return null
    val next = when {
        repeatMode == Player.REPEAT_MODE_ONE -> current
        current < ids.lastIndex -> current + 1
        repeatMode == Player.REPEAT_MODE_ALL -> 0
        else -> return null
    }
    val slot = order?.get(next) ?: next
    // A replacement queue can arrive before the matching track metadata.
    return queueTracks.getOrNull(slot)?.takeIf { it.id == ids.getOrNull(slot) }
}

@Composable
internal fun TvPlayer(
    state: AppUiState,
    onPrevious: () -> Unit,
    onToggle: () -> Unit,
    onNext: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val pb = state.playback
    val next = remember(
        pb.queueTrackIds, pb.currentTrackId, pb.currentIndex, pb.shuffleOrder,
        state.queueTracks, state.shuffleEnabled, state.repeatMode,
    ) { state.tvNextTrack() }

    BoxWithConstraints(Modifier.fillMaxSize().padding(top = 72.dp, bottom = 52.dp)) {
        val compact = maxHeight < 380.dp || maxWidth < 760.dp || LocalDensity.current.fontScale > 1.2f
        val short = maxHeight < 300.dp
        val titleSize = if (compact) 28.sp else 45.sp
        val coverSize = minOf(maxWidth * 0.367f, maxHeight)
        Row(
            Modifier.fillMaxSize().padding(horizontal = maxWidth * 0.065f),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TvCover(pb.coverArtId, Modifier.size(coverSize).clip(RoundedCornerShape(14.dp)), hero = true)
            Spacer(Modifier.width(this@BoxWithConstraints.maxWidth * 0.07f))
            Column(Modifier.weight(1f)) {
                Text(
                    text = pb.title.ifBlank { stringResource(R.string.android_player_nothing_playing) },
                    style = type.display.copy(fontSize = titleSize, lineHeight = 1.15.em, letterSpacing = (-0.035).em),
                    color = colors.textPrimary,
                    maxLines = if (compact) 1 else 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (pb.artist.isNotBlank()) {
                    Text(
                        text = pb.artist,
                        modifier = Modifier.padding(top = if (compact) 2.dp else 6.dp),
                        style = type.body.copy(fontSize = if (compact) 18.sp else 22.sp, lineHeight = 1.2.em),
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (!short && pb.album.isNotBlank()) {
                    Text(
                        text = pb.album,
                        modifier = Modifier.padding(top = 2.dp),
                        style = type.body.copy(fontSize = 17.sp),
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }

                Spacer(Modifier.height(if (compact) 8.dp else 28.dp))
                TvTimeRail(pb.positionMs, pb.durationMs)
                Spacer(Modifier.height(if (compact) 6.dp else 10.dp))
                TvTransport(
                    showPause = pb.tvPlaybackActive,
                    onPrevious = onPrevious,
                    onToggle = onToggle,
                    onNext = onNext,
                )
                if (next != null && !short) {
                    Spacer(Modifier.height(if (compact) 12.dp else 25.dp))
                    HorizontalDivider(color = colors.borderDefault)
                    TvUpNext(next)
                }
            }
        }
    }
}

@Composable
internal fun TvProgress(positionMs: Long, durationMs: Long, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val fraction = if (durationMs > 0) (positionMs.toFloat() / durationMs).coerceIn(0f, 1f) else 0f
    Box(modifier.progressSemantics(fraction).background(colors.textSecondary.copy(alpha = 0.3f), CircleShape)) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(fraction).background(colors.leafText, CircleShape))
    }
}

@Composable
private fun TvTimeRail(positionMs: Long, durationMs: Long) {
    val color = LocalSoulbeetColors.current.textSecondary
    val style = LocalSoulbeetTypography.current.monoSm.copy(fontSize = 14.sp, lineHeight = 18.sp)
    val elapsed = remember(positionMs / 1_000L) { FormattingUtils.formatDurationMs(positionMs) }
    val total = remember(durationMs) { FormattingUtils.formatDurationMs(durationMs) }
    TvProgress(positionMs, durationMs, Modifier.fillMaxWidth().height(5.dp))
    Row(Modifier.fillMaxWidth().padding(top = 7.dp), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(elapsed, style = style, color = color)
        if (durationMs > 0) Text(total, style = style, color = color)
    }
}

@Composable
private fun TvTransport(showPause: Boolean, onPrevious: () -> Unit, onToggle: () -> Unit, onNext: () -> Unit) {
    val center = remember { FocusRequester() }
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TvControl(Icons.Filled.SkipPrevious, stringResource(R.string.android_player_prev_cd), onPrevious)
        TvControl(
            icon = if (showPause) Icons.Filled.Pause else Icons.Filled.PlayArrow,
            label = stringResource(if (showPause) R.string.android_player_pause_cd else R.string.android_player_play_cd),
            onClick = onToggle,
            modifier = Modifier.focusRequester(center),
            primary = true,
        )
        TvControl(Icons.Filled.SkipNext, stringResource(R.string.android_player_next_cd), onNext)
    }
    LaunchedEffect(center) { center.requestFocus() }
}

@Composable
private fun TvControl(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    primary: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    var focused by remember { mutableStateOf(false) }
    Box(
        modifier
            .size(if (primary) 68.dp else 58.dp)
            .onFocusChanged { focused = it.isFocused }
            .border(2.dp, if (focused) colors.textPrimary else Color.Transparent, CircleShape)
            .padding(5.dp)
            .clip(CircleShape)
            .background(if (focused) colors.leafSolid else Color.Transparent)
            .clickable(role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = label,
            tint = if (focused) colors.leafInk else colors.textPrimary,
            modifier = Modifier.size(if (primary) 34.dp else 30.dp),
        )
    }
}

@Composable
private fun TvUpNext(track: FfiTrack) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        Modifier.fillMaxWidth().padding(top = 15.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text(
            text = stringResource(R.string.android_queue_up_next),
            style = type.body.copy(fontSize = 14.sp),
            color = colors.textSecondary,
            maxLines = 1,
        )
        TvCover(track.coverArtId, Modifier.size(29.dp).clip(RoundedCornerShape(4.dp)))
        Text(
            text = buildAnnotatedString {
                append(track.title)
                if (track.artistName.isNotBlank()) {
                    withStyle(SpanStyle(color = colors.textSecondary, fontWeight = FontWeight.Medium)) {
                        append(" · ")
                        append(track.artistName)
                    }
                }
            },
            modifier = Modifier.weight(1f),
            style = type.titleMd.copy(fontSize = 16.sp),
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
