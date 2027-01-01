package org.soulbeet.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

internal val PlayPillHeight = 48.dp
internal val PlayPillSides = 16.dp

/** What the icon takes in front of the word. */
internal val PlayPillIcon = 18.dp + 8.dp

internal val pillWord: TextStyle
    @Composable get() = LocalSoulbeetTypography.current.body.copy(fontSize = 15.sp, lineHeight = 20.sp)
internal val playWord: TextStyle
    @Composable get() = pillWord.copy(fontWeight = FontWeight.SemiBold)

/** The main Play of a page or a sheet. Without room for its [word] it is a circle that only says it. */
@Composable
internal fun PlayPill(
    word: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    /** The songs are on their way. It takes no press then. */
    isLoading: Boolean = false,
    hasWord: Boolean = true,
    hasSign: Boolean = true,
    sides: Dp = PlayPillSides,
    height: Dp = PlayPillHeight,
) {
    val colors = LocalSoulbeetColors.current
    val loading = stringResource(R.string.android_common_loading)
    Box(
        contentAlignment = Alignment.Center,
        modifier = modifier
            .alpha(if (enabled || isLoading) 1f else SWITCHED_OFF)
            .clip(SoulbeetShapes.full)
            .background(colors.leafSolid)
            .clickable(enabled = enabled, role = Role.Button) { if (!isLoading) onClick() }
            .semantics {
                if (!hasWord) contentDescription = word
                if (isLoading) stateDescription = loading
            }
            .then(if (hasWord) Modifier else Modifier.size(height)),
    ) {
        when {
            hasWord -> PillWords(
                PlayTriangle.takeIf { hasSign }, word, playWord.copy(color = colors.leafInk),
                sides = sides, height = height, isLoading = isLoading,
            )
            else -> PlaySignIcon(playSign(isPlaying = false, isLoading), 20.dp, colors.leafInk)
        }
    }
}

/** An icon and a word as every pill beside Play has them. The ring takes the place of the icon. */
@Composable
internal fun PillWords(
    icon: ImageVector?,
    word: String,
    style: TextStyle,
    sides: Dp = PlayPillSides,
    height: Dp = PlayPillHeight,
    isLoading: Boolean = false,
) {
    Row(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.heightIn(min = height).padding(horizontal = sides),
    ) {
        if (isLoading) {
            CircularProgressIndicator(Modifier.size(18.dp), color = style.color, strokeWidth = 2.dp)
        } else if (icon != null) {
            Icon(icon, contentDescription = null, tint = style.color, modifier = Modifier.size(18.dp))
        }
        Text(word, style = style, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
    }
}

/** How wide [word] is as Text draws it, with what the theme adds between the letters. */
@Composable
internal fun wordWidth(word: String, style: TextStyle): Dp {
    val width = rememberTextMeasurer().measure(word, LocalTextStyle.current.merge(style)).size.width
    return with(LocalDensity.current) { width.toDp() }
}
