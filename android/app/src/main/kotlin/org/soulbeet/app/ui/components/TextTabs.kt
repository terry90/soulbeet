package org.soulbeet.app.ui.components

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography

/** From here on a page is wide: its tabs stay together, and a row has room for album and length. */
internal val WidePage = 600.dp

/** From one line of the page to the other, and never closer than this. */
private object SpreadOut : Arrangement.Horizontal {
    override val spacing: Dp = 20.dp

    override fun Density.arrange(
        totalSize: Int,
        sizes: IntArray,
        layoutDirection: LayoutDirection,
        outPositions: IntArray,
    ) = with(Arrangement.SpaceBetween) { arrange(totalSize, sizes, layoutDirection, outPositions) }
}

/**
 * Words on a line, the chosen one with its part of the line in the accent. It is as wide as the
 * page, [margin] included, so words that need more room than there is slide out at its edges.
 */
@Composable
internal fun <T> TextTabs(
    tabs: List<Pair<T, String>>,
    selected: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    margin: Dp = 16.dp,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val accent = colors.accentSolid
    BoxWithConstraints(modifier.fillMaxWidth()) {
        HorizontalDivider(
            color = colors.borderSubtle,
            modifier = Modifier.align(Alignment.BottomCenter).padding(horizontal = margin),
        )
        Row(
            horizontalArrangement = if (maxWidth < WidePage) SpreadOut else Arrangement.spacedBy(36.dp),
            modifier = Modifier
                .horizontalScroll(rememberScrollState())
                .widthIn(min = maxWidth)
                .padding(horizontal = margin)
                .selectableGroup(),
        ) {
            tabs.forEach { (tab, label) ->
                val chosen = tab == selected
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .selectable(selected = chosen, role = Role.Tab) { onSelect(tab) }
                        .heightIn(min = 48.dp)
                        .drawBehind {
                            if (!chosen) return@drawBehind
                            val line = 2.dp.toPx()
                            drawRect(accent, Offset(0f, size.height - line), Size(size.width, line))
                        },
                ) {
                    Text(
                        text = label,
                        style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium),
                        color = if (chosen) colors.textPrimary else colors.textSecondary,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
    }
}
