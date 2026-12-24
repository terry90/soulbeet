package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.PlaylistAdd
import androidx.compose.material.icons.filled.Add
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

private val ChipSide = 14.dp
private val ChipIcon = 16.dp
private val ChipGap = 6.dp
private val BetweenChips = 8.dp
private val Circle = 36.dp

/**
 * New Playlist and Import Playlist side by side. Where the words of both do not fit, New Playlist is
 * only its plus, and then Import Playlist only its icon.
 */
@Composable
internal fun PlaylistLibraryButtons(enabled: Boolean, onNew: () -> Unit, onImport: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold)
    val new = stringResource(R.string.android_common_new_playlist)
    val import = stringResource(R.string.playlists_import_title)
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    fun wide(word: String) = with(density) { measurer.measure(word, style, softWrap = false).size.width.toDp() } +
        ChipSide * 2 + ChipIcon + ChipGap
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val onlyPlus = wide(new) + BetweenChips + wide(import) > maxWidth
        val onlyIcons = Circle + BetweenChips + wide(import) > maxWidth
        // The targets of two circles need more room than their ink.
        val gap = if (onlyIcons) 12.dp else BetweenChips
        Row(horizontalArrangement = Arrangement.spacedBy(gap), verticalAlignment = Alignment.CenterVertically) {
            Chip(
                icon = Icons.Filled.Add,
                label = new,
                iconOnly = onlyPlus,
                style = style,
                fill = colors.leafSolid,
                ink = colors.leafInk,
                enabled = enabled,
                onClick = onNew,
            )
            Chip(
                icon = Icons.AutoMirrored.Rounded.PlaylistAdd,
                label = import,
                iconOnly = onlyIcons,
                style = style,
                fill = colors.accentSurface,
                ink = colors.accentText,
                border = BorderStroke(1.dp, colors.accentSolid.copy(alpha = 0.45f)),
                enabled = enabled,
                onClick = onImport,
            )
        }
    }
}

/** The 48 wide target around the 36 wide plus takes no room beside it. */
private fun Modifier.inkOnTheMargin() = layout { measurable, constraints ->
    val target = measurable.measure(constraints)
    val side = 6.dp.roundToPx()
    layout(target.width - side * 2, target.height) { target.place(-side, 0) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Chip(
    icon: ImageVector,
    label: String,
    iconOnly: Boolean,
    style: TextStyle,
    fill: Color,
    ink: Color,
    enabled: Boolean,
    onClick: () -> Unit,
    border: BorderStroke? = null,
) {
    val chip: @Composable () -> Unit = {
        Surface(
            onClick = onClick,
            enabled = enabled,
            color = fill,
            contentColor = ink,
            shape = SoulbeetShapes.full,
            border = border,
            modifier = Modifier.alpha(if (enabled) 1f else 0.4f),
        ) {
            Row(
                modifier = Modifier
                    .heightIn(min = Circle)
                    .widthIn(min = Circle)
                    .padding(horizontal = if (iconOnly) 0.dp else ChipSide, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(ChipGap, Alignment.CenterHorizontally),
            ) {
                Icon(icon, contentDescription = label.takeIf { iconOnly }, modifier = Modifier.size(ChipIcon))
                if (!iconOnly) Text(label, style = style, maxLines = 1, softWrap = false)
            }
        }
    }
    if (!iconOnly) return chip()
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(label) } },
        state = rememberTooltipState(),
        modifier = Modifier.inkOnTheMargin(),
        content = chip,
    )
}
