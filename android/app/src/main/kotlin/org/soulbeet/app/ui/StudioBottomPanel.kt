package org.soulbeet.app.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.compose.ui.util.lerp
import org.soulbeet.app.AppTab
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.ui.components.overlapping
import org.soulbeet.app.ui.components.tabIcon

private val InactiveTab = Color(0xFFC5BDD7)
private val SelectedIcon = Color(0xFF9FFBDD)

internal fun miniPlayerGradient(tint: Color, surface: Color, canvas: Color): List<Color> {
    // Leave room for the swipe highlight over bright covers.
    val strength = lerp(0.33f, 0.26f, (2f * tint.luminance() - 1f).coerceIn(0f, 1f))
    return listOf(tint.copy(alpha = strength).compositeOver(surface), tint.copy(alpha = 0.07f).compositeOver(surface), canvas)
}

internal fun useSideBySidePlayer(width: Dp, height: Dp, sideInset: Dp, verticalInsets: Dp): Boolean {
    if (width < 560.dp || height >= 480.dp || width < height * 1.25f) return false
    // At 150% text the toolbar and stacked remote player use about 265 dp before system bars.
    // Keep room for a library row even when the cutout leaves less than 260 dp per half.
    return height - verticalInsets < 360.dp || width - sideInset * 2 >= 520.dp
}

@Composable
internal fun StudioBottomPanel(
    selectedTab: AppTab,
    onSelectTab: (AppTab) -> Unit,
    artAuthority: String,
    coverArtId: String?,
    showPlayer: Boolean,
    player: @Composable (onArtworkTint: (Color) -> Unit) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val surface = if (colors.isOled) colors.surface else Color(0xFF1A102A)
    val corner = if (showPlayer) 26.dp else 18.dp
    var swatch by remember(artAuthority, coverArtId?.trim(), showPlayer) { mutableStateOf(Color.Unspecified) }
    val tint = animateColorAsState(
        targetValue = if (swatch == Color.Unspecified) surface else swatch,
        animationSpec = tween(320),
        label = "player and navigation tint",
    )

    BoxWithConstraints(Modifier.fillMaxWidth().testTag("StudioBottomPanel")) {
        // Keep the seek preview outside the clipped background. Surface blocks taps on covered rows.
        Surface(
            modifier = Modifier.matchParentSize(),
            shape = RoundedCornerShape(topStart = corner, topEnd = corner),
            color = if (colors.isOled) colors.surface else Color(0xFF1B102B),
            shadowElevation = 4.dp,
            border = BorderStroke(1.dp, colors.borderDefault),
        ) {
            if (showPlayer) {
                Box(
                    Modifier.fillMaxSize().drawWithCache {
                        val stops = miniPlayerGradient(tint.value, surface, colors.canvas)
                        // Project the whole panel onto the gradient axis, including wide foldables.
                        val slope = 0.364f
                        val run = (size.height + slope * size.width) / (1 + slope * slope)
                        val brush = Brush.linearGradient(
                            0f to stops[0], 0.6f to stops[1], 1f to stops[2],
                            end = Offset(run * slope, run),
                        )
                        onDrawBehind { drawRect(brush) }
                    },
                )
            }
        }
        val safe = WindowInsets.navigationBars.union(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
        val content = Modifier.fillMaxWidth()
        val direction = LocalLayoutDirection.current
        val insets = safe.asPaddingValues()
        val left = insets.calculateLeftPadding(direction)
        val right = insets.calculateRightPadding(direction)
        val margin = maxOf(left, right)
        val bars = WindowInsets.systemBars.asPaddingValues()
        val verticalInsets = bars.calculateTopPadding() + bars.calculateBottomPadding()
        if (showPlayer && useSideBySidePlayer(maxWidth, maxHeight, margin, verticalInsets)) {
            // Center the divider when both halves fit. In tight windows let the song use the space opposite a cutout.
            val centered = maxWidth - margin * 2 >= 600.dp
            val edges = if (centered) safe.only(WindowInsetsSides.Bottom) else safe
            val tabWidth = (maxWidth - left - right - 300.dp).coerceAtLeast(216.dp)
            Row(
                modifier = content.windowInsetsPadding(edges)
                    .padding(horizontal = if (centered) margin else 0.dp)
                    .testTag("WidePlayerContent"),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                // The lower part of the seek target reaches over the edge, so that what can be seen
                // stands in the middle beside the tabs.
                Box(Modifier.weight(1f).padding(top = 14.dp).overlapping(top = 0.dp, bottom = 8.dp)) { player { swatch = it } }
                VerticalDivider(Modifier.height(52.dp).testTag("PlayerDivider"), color = colors.borderDefault)
                val tabs = if (centered) Modifier.weight(1f) else Modifier.width(tabWidth)
                SoulbeetBottomNavigationBar(selectedTab, onSelectTab, tabs)
            }
        } else {
            Column(content.windowInsetsPadding(safe).padding(top = if (showPlayer) 9.dp else 4.dp)) {
                if (showPlayer) {
                    Box {
                        player { swatch = it }
                        // The rail is 29 dp above the end of its hit area. Tab icons start 7 dp below it.
                        HorizontalDivider(
                            modifier = Modifier.align(Alignment.BottomCenter)
                                .padding(start = 22.dp, end = 22.dp, bottom = 10.5.dp)
                                .testTag("PlayerDivider"),
                            color = colors.borderDefault,
                        )
                    }
                }
                SoulbeetBottomNavigationBar(selectedTab, onSelectTab)
            }
        }
    }
}

@Composable
internal fun SoulbeetBottomNavigationBar(
    selectedTab: AppTab,
    onSelectTab: (AppTab) -> Unit,
    modifier: Modifier = Modifier,
) {
    val labels = AppTab.entries.map { stringResource(it.labelRes()) }
    val measurer = rememberTextMeasurer()
    val style = LocalSoulbeetTypography.current.bodySm.copy(
        fontSize = 12.sp,
        lineHeight = 15.sp,
        letterSpacing = (-0.014).em,
        fontWeight = FontWeight.Bold,
    )
    BoxWithConstraints(modifier.fillMaxWidth()) {
        // Rotation can report zero available width for one frame.
        if (maxWidth <= 0.dp) return@BoxWithConstraints
        val margin = if (maxWidth <= 360.dp) 7.dp else 12.dp
        val slotWidth = (maxWidth - margin * 2) / labels.size
        // Measure the selected weight so changing tabs never shifts or clips a translated label.
        val density = LocalDensity.current
        val scale = remember(labels, measurer, slotWidth, style, density) {
            val widest = labels.maxOf { measurer.measure(it, style, softWrap = false).size.width }
            with(density) { ((slotWidth - 2.dp).toPx() / widest).coerceIn(0.5f, 1f) }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = margin).selectableGroup()) {
            AppTab.entries.forEachIndexed { index, tab ->
                val selected = selectedTab == tab
                val interaction = remember { MutableInteractionSource() }
                val pressed by interaction.collectIsPressedAsState()
                val hovered by interaction.collectIsHoveredAsState()
                val zoom = animateFloatAsState(
                    when {
                        pressed -> 0.91f
                        hovered -> 1.05f
                        else -> 1f
                    },
                    tween(140),
                    label = "tab feedback",
                )
                val labelColor = if (selected || hovered) Color.White else InactiveTab
                Column(
                    Modifier.weight(1f)
                        .heightIn(min = 54.dp)
                        .clip(RoundedCornerShape(13.dp))
                        .selectable(
                            selected = selected,
                            role = Role.Tab,
                            interactionSource = interaction,
                            indication = ripple(color = Color.White),
                            onClick = { onSelectTab(tab) },
                        )
                        .padding(vertical = 7.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(3.dp, Alignment.Top),
                ) {
                    Icon(
                        imageVector = tab.tabIcon(selected),
                        contentDescription = null,
                        tint = if (selected) SelectedIcon else labelColor,
                        modifier = Modifier.size(22.dp).testTag("TabIcon-${tab.name}").graphicsLayer {
                            scaleX = zoom.value
                            scaleY = zoom.value
                        },
                    )
                    Text(
                        text = labels[index],
                        color = labelColor,
                        style = style.copy(
                            fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
                            fontSize = style.fontSize * scale,
                            lineHeight = style.lineHeight * scale,
                        ),
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}
