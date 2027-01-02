package org.soulbeet.app.ui.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors

/** A button that cannot be used now and keeps its place. */
internal const val SWITCHED_OFF = 0.4f

/** An item always uses the same disc, whether it is a song, album, mix or mood. */
internal enum class PlaySize(val disc: Dp) {
    ITEM(32.dp),
    MINI(36.dp),
    HEAD(40.dp),
    MEMBER(56.dp),
    PLAYER_SMALL(58.dp),
    PLAYER(64.dp),
    PLAYER_SQUARE(80.dp),
}

internal enum class PlaySign { PLAY, PAUSE, LOADING }

/** The disc of every Play button, without the button. */
@Composable
internal fun PlayDisc(
    size: PlaySize,
    modifier: Modifier = Modifier,
    sign: PlaySign = PlaySign.PLAY,
    isOff: Boolean = false,
    /** A mouse or the keyboard is on its button. */
    isAimedAt: Boolean = false,
    pressed: Boolean = false,
    /** A ring turns around the sign while the song loads. */
    isBuffering: Boolean = false,
    /** In place of the sign, where a press does something else. */
    other: ImageVector? = null,
) {
    val colors = LocalSoulbeetColors.current
    val isSolid = size != PlaySize.ITEM || sign != PlaySign.PLAY
    val fill = if (isSolid) colors.leafSolid else Color(0xB30D091B)
    val ink = if (isSolid) colors.leafInk else Color(0xFFFFFBFF)
    val rim = when {
        isAimedAt && !isOff -> Modifier.border(1.5.dp, Color.White.copy(alpha = 0.6f), CircleShape)
        !isSolid -> Modifier.border(1.dp, Color.White.copy(alpha = 0.32f), CircleShape)
        else -> Modifier
    }
    val scale by animateFloatAsState(if (pressed) 0.94f else 1f, tween(if (pressed) 65 else 108), label = "Press")
    Box(
        contentAlignment = Alignment.Center,
        modifier = modifier
            .alpha(if (isOff) SWITCHED_OFF else 1f)
            .size(size.disc)
            .background(fill, CircleShape)
            .then(rim),
    ) {
        if (isBuffering) {
            CircularProgressIndicator(
                color = ink.copy(alpha = 0.72f),
                trackColor = ink.copy(alpha = 0.18f),
                strokeWidth = 2.5.dp,
                modifier = Modifier.size(size.disc - 8.dp),
            )
        }
        Box(Modifier.graphicsLayer {
            scaleX = scale
            scaleY = scale
        }) {
            PlaySignIcon(sign, size.disc * (17f / 32f), ink, other)
        }
    }
}

/** The sign alone, centered for the eye. */
@Composable
internal fun PlaySignIcon(sign: PlaySign, size: Dp, tint: Color, other: ImageVector? = null) {
    when {
        other != null -> Icon(other, null, Modifier.size(size), tint)
        sign == PlaySign.PLAY -> Icon(PlayTriangle, null, Modifier.size(size), tint)
        sign == PlaySign.PAUSE -> Canvas(Modifier.size(size)) {
            val unit = this.size.width / 24f
            val bar = Size(5.25f * unit, 17.6f * unit)
            val corner = CornerRadius(1.7f * unit)
            drawRoundRect(tint, Offset(4.6f * unit, 3.2f * unit), bar, corner)
            drawRoundRect(tint, Offset(14.15f * unit, 3.2f * unit), bar, corner)
        }
        else -> CircularProgressIndicator(Modifier.size(size), color = tint, strokeWidth = 2.dp)
    }
}

/** A disc with at least 48 dp for the press. Its [name] says Pause while it shows Pause, as [playName] does. */
@Composable
internal fun PlayButton(
    name: String,
    size: PlaySize,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    isPlaying: Boolean = false,
    isLoading: Boolean = false,
    enabled: Boolean = true,
) {
    val presses = remember { MutableInteractionSource() }
    val pressed by presses.collectIsPressedAsState()
    Box(
        contentAlignment = Alignment.Center,
        modifier = modifier
            .size(size.disc.coerceAtLeast(48.dp))
            .clip(CircleShape)
            .clickable(presses, indication = null, enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = name },
    ) {
        PlayDisc(
            size, sign = playSign(isPlaying, isLoading), isOff = !enabled && !isLoading,
            isAimedAt = presses.isAimedAt(), pressed = pressed,
        )
    }
}

internal fun playSign(isPlaying: Boolean, isLoading: Boolean = false): PlaySign = when {
    isLoading -> PlaySign.LOADING
    isPlaying -> PlaySign.PAUSE
    else -> PlaySign.PLAY
}

/** What the button that plays [title] is called. */
@Composable
internal fun playName(
    title: String,
    isPlaying: Boolean,
    play: String = stringResource(R.string.android_common_play_item_cd, title),
): String = if (isPlaying) stringResource(R.string.android_player_pause_cd) + " · " + title else play

/** A mouse or the keyboard is on the button. A finger never is. */
@Composable
internal fun InteractionSource.isAimedAt(): Boolean {
    val isHovered by collectIsHoveredAsState()
    val isFocused by collectIsFocusedAsState()
    return isHovered || isFocused
}
