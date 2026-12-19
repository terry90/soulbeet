package org.soulbeet.app.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppTab

private const val HOME_PATH = "M3.3 10.1L10.1 4c1.3 -1.1 2.5 -1.1 3.8 0l6.8 6.1c0.6 0.6 0.9 1.4 0.8 2.3l-1 6.6c-0.2 1.2 -1.2 2 -2.5 2h-2.3c-0.9 0 -1.7 -0.7 -1.7 -1.6v-2.8a2 2 0 0 0 -4 0v2.8c0 0.9 -0.8 1.6 -1.7 1.6H6c-1.3 0 -2.3 -0.8 -2.5 -2l-1 -6.6c-0.1 -0.9 0.2 -1.7 0.8 -2.3Z"
private const val DISCOVER_PATH = "M10 3c1.1 7 2 8 8.5 9.5C12 14 11.1 15 10 22c-1.1 -7 -2 -8 -8.5 -9.5C8 11 8.9 10 10 3Z M19 1v6M16 4h6M20 17v4M18 19h4"
private const val SEARCH_PATH = "M2.7 10.6a7.9 7.9 0 1 1 15.8 0a7.9 7.9 0 1 1 -15.8 0Z M16.4 16.4L21.3 21.3"
private const val LIBRARY_PATH = "M3.4 3.3h1.5a1.1 1.1 0 0 1 1.1 1.1v15.2a1.1 1.1 0 0 1 -1.1 1.1H3.4a1.1 1.1 0 0 1 -1.1 -1.1V4.4a1.1 1.1 0 0 1 1.1 -1.1Z M10 3.3v17.4 M14.2 5.2L17.7 4L22 19.8l-3.5 1Z"

@Composable
internal fun AppTab.tabIcon(selected: Boolean = false): ImageVector = remember(this, selected) {
    val data = when (this) {
        AppTab.HOME -> HOME_PATH
        AppTab.DISCOVER -> DISCOVER_PATH
        AppTab.SEARCH -> SEARCH_PATH
        AppTab.LIBRARY -> LIBRARY_PATH
    }
    ImageVector.Builder(
        name = "Soulbeet.${name}",
        defaultWidth = 24.dp,
        defaultHeight = 24.dp,
        viewportWidth = 24f,
        viewportHeight = 24f,
    ).addPath(
        pathData = addPathNodes(data),
        stroke = SolidColor(Color.Black),
        strokeLineWidth = if (selected) 2.15f else 1.75f,
        strokeLineCap = StrokeCap.Round,
        strokeLineJoin = StrokeJoin.Round,
    ).build()
}
