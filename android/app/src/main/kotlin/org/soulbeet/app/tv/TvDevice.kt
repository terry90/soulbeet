package org.soulbeet.app.tv

import org.soulbeet.app.ui.components.requestFocusIfPresent
import androidx.compose.foundation.background
import androidx.compose.foundation.basicMarquee
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Tv
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

@Composable
internal fun TvDevice(deviceName: String, onDisconnect: (() -> Unit)?) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val label = stringResource(R.string.android_settings_disconnect_server)
    var focused by remember(onDisconnect != null) { mutableStateOf(false) }
    var confirming by rememberSaveable(onDisconnect != null) { mutableStateOf(false) }
    val action = if (onDisconnect == null) Modifier else Modifier
        .onFocusChanged { focused = it.isFocused }
        .clip(SoulbeetShapes.full)
        .border(2.dp, if (focused) colors.textPrimary else Color.Transparent, SoulbeetShapes.full)
        .background(if (focused) colors.leafSolid else Color.Transparent)
        .clickable(role = Role.Button, onClickLabel = label) { confirming = true }
    Row(
        Modifier.widthIn(max = 280.dp).then(action).padding(horizontal = 10.dp, vertical = 3.dp),
        horizontalArrangement = Arrangement.spacedBy(9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Outlined.Tv, null, Modifier.size(19.dp), tint = if (focused) colors.leafInk else colors.leafText)
        Text(
            text = if (focused) label else deviceName.ifBlank { stringResource(R.string.android_tv_name) },
            modifier = if (focused) Modifier.basicMarquee() else Modifier,
            style = type.body,
            color = if (focused) colors.leafInk else colors.textSecondary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }

    if (confirming && onDisconnect != null) {
        val cancel = remember { FocusRequester() }
        var disconnectFocused by remember { mutableStateOf(false) }
        AlertDialog(
            onDismissRequest = { confirming = false },
            containerColor = colors.surfaceHigh,
            title = {
                Text(stringResource(R.string.android_settings_disconnect_q), style = type.titleMd, color = colors.textPrimary)
            },
            text = {
                Text(
                    stringResource(R.string.android_settings_disconnect_body),
                    Modifier.verticalScroll(rememberScrollState()),
                    style = type.body,
                    color = colors.textSecondary,
                )
            },
            dismissButton = {
                TvAction(stringResource(R.string.android_common_cancel), { confirming = false }, Modifier.focusRequester(cancel))
                LaunchedEffect(Unit) { cancel.requestFocusIfPresent() }
            },
            confirmButton = {
                Button(
                    onClick = {
                        confirming = false
                        onDisconnect()
                    },
                    modifier = Modifier.onFocusChanged { disconnectFocused = it.isFocused }
                        .border(2.dp, if (disconnectFocused) colors.textPrimary else Color.Transparent, SoulbeetShapes.full)
                        .padding(5.dp),
                    shape = SoulbeetShapes.full,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = if (disconnectFocused) colors.crimsonSolid else colors.crimsonSurface,
                        contentColor = if (disconnectFocused) colors.textPrimary else colors.crimsonText,
                    ),
                ) {
                    Text(stringResource(R.string.android_settings_disconnect_btn), style = type.titleMd)
                }
            },
        )
    }
}
