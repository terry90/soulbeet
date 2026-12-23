package org.soulbeet.app.ui.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp
import org.soulbeet.core.FfiDevicePlatform

// The shapes of the website, see `ui/src/components/icons.rs`.
private val Monitor = deviceIcon("Monitor", "M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2H4a2 2 0 0 1 -2 -2V5a2 2 0 0 1 2 -2Z M8 21h8 M12 17v4")
private val Laptop = deviceIcon("Laptop", "M20 16V7a2 2 0 0 0 -2 -2H6a2 2 0 0 0 -2 2v9m16 0H4m16 0l1.28 2.55a1 1 0 0 1 -0.9 1.45H3.62a1 1 0 0 1 -0.9 -1.45L4 16")
private val Phone = deviceIcon("Phone", "M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1 -2 2H7a2 2 0 0 1 -2 -2V4a2 2 0 0 1 2 -2Z M12 18h0.01")
private val Car = deviceIcon("Car", "M19 17h2c0.6 0 1 -0.4 1 -1v-3c0 -0.9 -0.7 -1.7 -1.5 -1.9C18.7 10.6 16 10 16 10s-1.3 -1.4 -2.2 -2.3c-0.5 -0.4 -1.1 -0.7 -1.8 -0.7H5c-0.6 0 -1.1 0.4 -1.4 0.9l-1.4 2.9A3.7 3.7 0 0 0 2 12v4c0 0.6 0.4 1 1 1h2 M5 17a2 2 0 1 0 4 0a2 2 0 1 0 -4 0 M9 17h6 M15 17a2 2 0 1 0 4 0a2 2 0 1 0 -4 0")

private fun deviceIcon(name: String, path: String): ImageVector = ImageVector.Builder(
    name = "Soulbeet.$name",
    defaultWidth = 24.dp,
    defaultHeight = 24.dp,
    viewportWidth = 24f,
    viewportHeight = 24f,
).addPath(
    pathData = addPathNodes(path),
    stroke = SolidColor(Color.Black),
    strokeLineWidth = 1.75f,
    strokeLineCap = StrokeCap.Round,
    strokeLineJoin = StrokeJoin.Round,
).build()

internal fun devicePlatformIcon(platform: FfiDevicePlatform): ImageVector = when (platform) {
    FfiDevicePlatform.DESKTOP -> Monitor
    FfiDevicePlatform.WEB -> Laptop
    FfiDevicePlatform.ANDROID -> Phone
    FfiDevicePlatform.ANDROID_AUTO -> Car
}
