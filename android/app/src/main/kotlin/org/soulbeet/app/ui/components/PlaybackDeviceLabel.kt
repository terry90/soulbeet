package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.DirectionsCar
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Language
import androidx.compose.material.icons.filled.Smartphone
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiDevicePlatform

internal fun devicePlatformIcon(platform: FfiDevicePlatform): ImageVector =
    when (platform) {
        FfiDevicePlatform.DESKTOP -> Icons.Filled.Computer
        FfiDevicePlatform.WEB -> Icons.Filled.Language
        FfiDevicePlatform.ANDROID -> Icons.Filled.Smartphone
        FfiDevicePlatform.ANDROID_AUTO -> Icons.Filled.DirectionsCar
    }

@Composable
internal fun PlaybackDeviceLabel(device: FfiConnectDevice, playing: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val description = stringResource(
        if (playing) R.string.android_player_listening_on else R.string.android_player_controlling,
        device.name,
    )
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(
            imageVector = devicePlatformIcon(device.platform),
            contentDescription = null,
            tint = if (playing) colors.leafText else colors.textSecondary,
            modifier = Modifier.size(16.dp),
        )
        Box(Modifier.weight(1f, fill = false).clearAndSetSemantics { contentDescription = description }) {
            Text(
                text = device.name,
                style = LocalSoulbeetTypography.current.bodySm.copy(fontSize = 12.sp, lineHeight = 14.sp),
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Icon(
            imageVector = Icons.Filled.KeyboardArrowDown,
            contentDescription = stringResource(R.string.android_player_devices),
            tint = colors.textSecondary,
            modifier = Modifier.size(16.dp),
        )
    }
}
