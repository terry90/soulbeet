package org.soulbeet.app.ui.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

private const val CLOUD_PATH = "M17.5 19H9a7 7 0 1 1 6.71 -9h1.79a4.5 4.5 0 1 1 0 9Z"
private const val PLAY_PATH = "M9.75 10.6v5.8a0.5 0.5 0 0 0 0.77 0.42l4.4 -2.9a0.5 0.5 0 0 0 0 -0.84l-4.4 -2.9a0.5 0.5 0 0 0 -0.77 0.42Z"

/** Downloads a song and plays it. The same drawing as on the website. */
internal val CloudPlay: ImageVector by lazy(LazyThreadSafetyMode.NONE) {
    val ink = SolidColor(Color.Black)
    ImageVector.Builder("Soulbeet.CloudPlay", 24.dp, 24.dp, viewportWidth = 24f, viewportHeight = 24f)
        .addPath(
            pathData = addPathNodes(CLOUD_PATH),
            stroke = ink,
            strokeLineWidth = 1.75f,
            strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
        )
        .addPath(pathData = addPathNodes(PLAY_PATH), fill = ink)
        .build()
}
