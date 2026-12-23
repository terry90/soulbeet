package org.soulbeet.app.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.media.R as MediaR

/** In place of what only the server has, while Offline only is on. */
@Composable
internal fun OfflineMessage(line: String, offline: OfflineShown, onGoOnline: () -> Unit, modifier: Modifier = Modifier) {
    ListMessage(
        icon = Icons.Outlined.CloudOff,
        title = stringResource(R.string.modal_offline_only),
        modifier = modifier,
        line = line,
        action = goOnlineWords(offline),
        onAction = onGoOnline,
        busy = offline == OfflineShown.GOING_ONLINE,
    )
}

/** What the button says that ends the mode. */
@Composable
internal fun goOnlineWords(offline: OfflineShown): String = stringResource(
    if (offline == OfflineShown.GOING_ONLINE) R.string.settings_navidrome_creds_connecting else MediaR.string.player_go_online,
)

/** Says the same above a list that can still be used. */
@Composable
internal fun OfflineStrip(line: String, offline: OfflineShown, onGoOnline: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            modifier = Modifier.padding(start = 12.dp, top = 12.dp, end = 12.dp),
        ) {
            Icon(Icons.Outlined.CloudOff, contentDescription = null, Modifier.size(24.dp), tint = colors.textSecondary)
            Column(Modifier.weight(1f)) {
                Text(
                    text = stringResource(R.string.modal_offline_only),
                    style = type.body.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                )
                Text(line, style = type.bodySm, color = colors.textSecondary)
                GoOnlineWords(offline, onGoOnline)
            }
        }
    }
}

/** Go online as a line of text. The word starts where the text above it starts. */
@Composable
internal fun GoOnlineWords(offline: OfflineShown, onGoOnline: () -> Unit) {
    val goOnline = stringResource(MediaR.string.player_go_online)
    val connecting = stringResource(R.string.settings_navidrome_creds_connecting)
    val isGoing = offline == OfflineShown.GOING_ONLINE
    Box(
        contentAlignment = Alignment.CenterStart,
        modifier = Modifier
            .offset(x = (-8).dp)
            .clip(SoulbeetShapes.sm)
            .clickable(role = Role.Button) { if (!isGoing) onGoOnline() }
            .heightIn(min = 48.dp)
            .padding(horizontal = 8.dp),
    ) {
        CompositionLocalProvider(LocalContentColor provides LocalSoulbeetColors.current.leafText) {
            ChangingWords(
                words = listOf(goOnline),
                showing = if (isGoing) connecting else goOnline,
                working = connecting,
                style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold),
                contentAlignment = Alignment.CenterStart,
            )
        }
    }
}
