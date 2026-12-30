package org.soulbeet.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.CastConnected
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.MusicPlace
import org.soulbeet.app.PlaceMark
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.playerFeedback
import org.soulbeet.app.ui.screens.PlayingBars

/** The button of the same player that opens Devices too, for when the strip is gone. */
internal class StripOpener {
    val button = FocusRequester()
    var usedStrip = false
}

/** Opened from the strip, Devices can close when the music is home. The strip that had the focus is gone by then. */
@Composable
internal fun rememberStripOpener(devicesOpen: Boolean, place: MusicPlace): StripOpener {
    val opener = remember { StripOpener() }
    LaunchedEffect(devicesOpen) {
        if (devicesOpen || !opener.usedStrip) return@LaunchedEffect
        opener.usedStrip = false
        if (place.alone == null) opener.button.requestFocusIfPresent()
    }
    return opener
}

/**
 * One line over the player while the music is somewhere else. The whole line opens Devices, and its
 * words stay in one place, whatever they say. [inside] is where its icon and its arrow stand. Where
 * the words have no room it is only a [sign] of 48 dp.
 */
@Composable
internal fun MusicStrip(
    place: MusicPlace,
    inside: Dp,
    opener: StripOpener,
    onOpen: () -> Unit,
    announce: Boolean,
    modifier: Modifier = Modifier,
    sign: Boolean = false,
) {
    val line = place.alone ?: return
    val colors = LocalSoulbeetColors.current
    val mark = place.mark
    val bad = mark == PlaceMark.Warning
    val ink = if (bad) colors.gold else colors.leafText
    // Two lines have their room from the start, so that a longer word moves nothing. A low and wide
    // screen keeps its room for the page: there large letters take the place of the bars.
    val (lines, bars) = LocalConfiguration.current.run {
        val low = screenHeightDp < 480 && screenWidthDp >= 480
        (if (low) 1 else 2) to (!low || fontScale <= 1.3f)
    }
    val style = LocalSoulbeetTypography.current.bodySm.copy(
        fontSize = 13.sp, lineHeight = 18.sp, fontWeight = FontWeight.SemiBold,
    )
    val measurer = rememberTextMeasurer()
    val press = remember { MutableInteractionSource() }
    val height = with(LocalDensity.current) { 13.sp.toDp() * (18f / 13) * lines } + 8.dp
    Row(
        modifier
            .then(if (sign) Modifier.size(48.dp) else Modifier.fillMaxWidth())
            .clip(SoulbeetShapes.md)
            .background(if (bad) colors.goldSurface else colors.leafSurface)
            .playerFeedback(press, rowActive = false)
            .clickable(
                interactionSource = press,
                indication = null,
                onClickLabel = stringResource(R.string.player_devices_title),
                role = Role.Button,
            ) {
                opener.usedStrip = true
                onOpen()
            }
            .then(
                if (sign) {
                    Modifier.semantics {
                        contentDescription = line
                        if (announce) liveRegion = LiveRegionMode.Polite
                    }
                } else {
                    Modifier.heightIn(min = maxOf(48.dp, height)).padding(horizontal = inside, vertical = 4.dp)
                },
            )
            .testTag("MusicStrip"),
        horizontalArrangement = Arrangement.spacedBy(if (sign) 4.dp else 8.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            when {
                mark !is PlaceMark.Device -> Icons.Outlined.WarningAmber
                mark.cast -> Icons.Outlined.CastConnected
                else -> devicePlatformIcon(mark.platform)
            },
            contentDescription = null, tint = ink, modifier = Modifier.size(18.dp),
        )
        if (bars) PlayingBars(ink, still = !(mark is PlaceMark.Device && mark.playing))
        if (sign) return@Row
        BoxWithConstraints(Modifier.weight(1f)) {
            val room = Constraints(maxWidth = constraints.maxWidth)
            val fitted = remember(line, room, lines, style, measurer) {
                place.shorter().firstOrNull {
                    !measurer.measure(it, style, maxLines = lines, constraints = room).hasVisualOverflow
                } ?: line
            }
            Text(
                fitted, style = style, color = ink, maxLines = lines, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { if (announce) liveRegion = LiveRegionMode.Polite },
            )
        }
        if (place.moving) {
            CircularProgressIndicator(color = ink, strokeWidth = 2.dp, modifier = Modifier.size(18.dp))
        } else {
            Icon(
                Icons.AutoMirrored.Outlined.KeyboardArrowRight,
                contentDescription = null, tint = ink, modifier = Modifier.size(18.dp),
            )
        }
    }
}
