package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.LiveShares
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.shareWords

/** Passes by at the top when someone shares music, and opens it. */
@Composable
internal fun LiveShareCard(live: LiveShares, onOpen: () -> Unit, onDismiss: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val words = shareWords(live.last)
    val strong = SpanStyle(colors.textPrimary, fontWeight = FontWeight.SemiBold)
    val (first, second) = if (live.count == 1) {
        words.sentence(strong) to words.music
    } else {
        val count = if (live.oneSender) {
            pluralStringResource(R.plurals.notifications_toast_shared_items, live.count, live.count, words.sender)
        } else {
            pluralStringResource(R.plurals.notifications_toast_new_count, live.count, live.count)
        }
        AnnotatedString(count, strong) to stringResource(R.string.notifications_toast_ready_to_preview)
    }
    // A narrow screen leaves the words more room with a sign for the button.
    val narrow = LocalConfiguration.current.screenWidthDp < 360
    val view = stringResource(R.string.notifications_view)
    Surface(
        onClick = onOpen,
        color = colors.surfaceHigh,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f)),
        shadowElevation = 8.dp,
        modifier = Modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
    ) {
        Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .size(36.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(colors.accentSurface)
                    .border(1.dp, colors.accentText.copy(alpha = 0.35f), RoundedCornerShape(10.dp)),
            ) {
                Icon(
                    imageVector = Icons.Rounded.NotificationsNone,
                    contentDescription = null,
                    tint = colors.accentText,
                    modifier = Modifier.size(18.dp),
                )
            }
            // The card floats and moves nothing, so it is as high as its words. Only the title of the
            // music can end after three rows.
            Column(Modifier.weight(1f).padding(start = 12.dp, end = 8.dp)) {
                Text(
                    text = first,
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
                Text(
                    text = second,
                    style = type.bodySm,
                    color = if (live.count == 1) colors.textPrimary else colors.textSecondary,
                    maxLines = if (live.count == 1) 3 else Int.MAX_VALUE,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    // A circle of 32 takes its own width in the row, the target reaches over the gaps.
                    .reachesOver(start = if (narrow) 6.dp else 0.dp, end = if (narrow) 6.dp else 0.dp, vertical = 6.dp)
                    .height(48.dp)
                    .widthIn(min = 44.dp)
                    .clickable(role = Role.Button, onClick = onOpen),
            ) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .height(32.dp)
                        .widthIn(min = 32.dp)
                        .background(colors.accentSolid, SoulbeetShapes.full)
                        .padding(horizontal = if (narrow) 0.dp else 14.dp),
                ) {
                    if (narrow) {
                        Icon(
                            imageVector = Icons.Filled.ChevronRight,
                            contentDescription = view,
                            tint = colors.textPrimary,
                            modifier = Modifier.size(18.dp),
                        )
                    } else {
                        Text(
                            text = view,
                            style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
            IconButton(
                onClick = onDismiss,
                modifier = Modifier.reachesOver(end = 8.dp, vertical = 6.dp).size(48.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Close,
                    contentDescription = stringResource(R.string.android_share_dismiss_banner_cd),
                    tint = colors.textSecondary,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}
