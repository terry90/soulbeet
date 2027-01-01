package org.soulbeet.app.ui.components

import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Pause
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
import androidx.compose.ui.graphics.compositeOver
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
    /** A ring turns around the sign while the song loads. */
    isBuffering: Boolean = false,
    /** In place of the sign, where a press does something else. */
    other: ImageVector? = null,
) {
    val colors = LocalSoulbeetColors.current
    val isSolid = size != PlaySize.ITEM || sign != PlaySign.PLAY || (isAimedAt && !isOff)
    // Keep the same contrast over artwork and plain rows.
    val fill = if (isSolid) colors.leafSolid else colors.leafSurface.compositeOver(colors.canvas)
    val ink = if (isSolid) colors.leafInk else colors.leafText
    Box(
        contentAlignment = Alignment.Center,
        modifier = modifier
            .alpha(if (isOff) SWITCHED_OFF else 1f)
            .size(size.disc)
            .background(fill, CircleShape),
    ) {
        if (isBuffering) {
            CircularProgressIndicator(
                color = ink.copy(alpha = 0.72f),
                trackColor = ink.copy(alpha = 0.18f),
                strokeWidth = 2.5.dp,
                modifier = Modifier.size(size.disc - 8.dp),
            )
        }
        PlaySignIcon(sign, size.disc / 2, ink, other)
    }
}

/** The sign alone, centered for the eye. */
@Composable
internal fun PlaySignIcon(sign: PlaySign, size: Dp, tint: Color, other: ImageVector? = null) {
    when {
        other != null -> Icon(other, null, Modifier.size(size), tint)
        // The weight of a triangle lies left of its middle.
        sign == PlaySign.PLAY -> Icon(PlayTriangle, null, Modifier.absoluteOffset(x = size / 12).size(size), tint)
        // Drawn smaller in its box than the triangle, so this makes them equally high.
        sign == PlaySign.PAUSE -> Icon(Icons.Filled.Pause, null, Modifier.requiredSize(size * 1.25f), tint)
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
    Box(
        contentAlignment = Alignment.Center,
        modifier = modifier
            .size(size.disc.coerceAtLeast(48.dp))
            .clip(CircleShape)
            .clickable(presses, LocalIndication.current, enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = name },
    ) {
        PlayDisc(size, sign = playSign(isPlaying, isLoading), isOff = !enabled && !isLoading, isAimedAt = presses.isAimedAt())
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
