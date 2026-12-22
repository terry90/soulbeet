package org.soulbeet.app.ui.components

import android.os.SystemClock
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.media.FailureAction
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.R as MediaR

/** The song cannot be rated or kept until it plays again. */
internal val PlaybackNotice?.hidesSongTools: Boolean
    get() = this != null && this != PlaybackNotice.Trying

/** The end of a double click on Retry is no second press. */
internal const val DOUBLE_PRESS_MS = 500L

internal val FailureAction.icon: ImageVector
    get() = when (this) {
        FailureAction.RETRY -> Icons.Outlined.Refresh
        FailureAction.GO_ONLINE -> Icons.Outlined.CloudOff
        FailureAction.OPEN_SETTINGS -> Icons.Outlined.Settings
    }

/** Keeps the room of a line that a message stands in for. */
internal fun Modifier.standsBehind(notice: PlaybackNotice?): Modifier =
    if (notice == null) this else alpha(0f).clearAndSetSemantics {}

/**
 * The artist [line], or the message in its place. The line underneath keeps its height, so nothing
 * around it moves. A message of two lines reaches into the space below.
 */
@Composable
internal fun PlaybackNoticeLine(
    notice: PlaybackNotice?,
    song: String,
    style: TextStyle,
    modifier: Modifier = Modifier,
    maxLines: Int = 1,
    @StringRes detail: Int? = null,
    announce: Boolean = true,
    line: @Composable () -> Unit,
) {
    if (notice == null) {
        Box(modifier) { line() }
        return
    }
    val failed = notice is PlaybackNotice.Failed
    val sentence = stringResource(detail ?: notice.detail)
    val spoken = if (failed && song.isNotBlank()) "$song. $sentence" else sentence
    Layout(
        modifier = modifier,
        content = {
            Box(Modifier.standsBehind(notice)) { line() }
            Text(
                text = stringResource(notice.label),
                style = style.copy(fontWeight = FontWeight.Medium),
                color = LocalSoulbeetColors.current.run { if (failed) crimsonText else textSecondary },
                maxLines = maxLines,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics {
                    contentDescription = spoken
                    if (failed && announce) liveRegion = LiveRegionMode.Polite
                },
            )
        },
    ) { measurables, constraints ->
        val free = constraints.copy(minWidth = 0, minHeight = 0)
        val behind = measurables[0].measure(free)
        val words = measurables[1].measure(free)
        layout(words.width.coerceAtLeast(constraints.minWidth), behind.height) {
            behind.place(0, 0)
            words.place(0, ((behind.height - words.height) / 2).coerceAtLeast(0))
        }
    }
}

/** What the Play button shows and does. It keeps its place when a song does not load. */
internal class PlayControl(
    val icon: ImageVector,
    val label: String,
    val action: FailureAction?,
    val waiting: Boolean,
    val enabled: Boolean,
    private val lastAttempt: LastAttempt,
) {
    val alpha: Float get() = if (enabled) 1f else 0.5f

    fun press(onToggle: () -> Unit, onRecover: (FailureAction) -> Unit) {
        val now = SystemClock.uptimeMillis()
        when {
            !enabled || now - lastAttempt.pressedAtMs < DOUBLE_PRESS_MS -> Unit
            action != null -> {
                lastAttempt.pressedAtMs = now
                onRecover(action)
            }
            else -> onToggle()
        }
    }
}

/** When the listener last asked for another attempt. */
internal class LastAttempt {
    var pressedAtMs = -DOUBLE_PRESS_MS
}

@Composable
internal fun playControl(notice: PlaybackNotice?, song: String, showPause: Boolean): PlayControl {
    val waiting = notice == PlaybackNotice.Retrying
    val pause = waiting || notice == PlaybackNotice.Trying || (notice == null && showPause)
    val action = (notice as? PlaybackNotice.Failed)?.cause?.action
    return PlayControl(
        icon = action?.icon ?: if (pause) Icons.Filled.Pause else Icons.Filled.PlayArrow,
        label = when {
            action == FailureAction.RETRY && song.isNotBlank() -> stringResource(MediaR.string.player_retry_song, song)
            action != null -> stringResource(action.label)
            pause -> stringResource(R.string.android_player_pause_cd)
            else -> stringResource(R.string.android_player_play_cd)
        },
        action = action,
        waiting = waiting,
        enabled = action != null || notice !is PlaybackNotice.Failed,
        lastAttempt = remember { LastAttempt() },
    )
}

@Composable
internal fun PlayControlIcon(control: PlayControl, tint: Color, size: Dp, modifier: Modifier = Modifier) {
    if (control.waiting) {
        CircularProgressIndicator(
            color = tint,
            strokeWidth = 2.dp,
            modifier = modifier.size(size).padding(size / 8)
                .clearAndSetSemantics { contentDescription = control.label },
        )
    } else {
        Icon(
            imageVector = control.icon,
            contentDescription = control.label,
            tint = tint,
            modifier = modifier.size(size),
        )
    }
}
