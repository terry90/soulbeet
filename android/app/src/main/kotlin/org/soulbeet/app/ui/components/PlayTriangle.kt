package org.soulbeet.app.ui.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.unit.dp

/** The triangle of the web app, 10.7 wide and 13.3 high in the middle of 18 dp. */
internal val PlayTriangle: ImageVector by lazy {
    ImageVector.Builder("PlayTriangle", defaultWidth = 18.dp, defaultHeight = 18.dp, viewportWidth = 27f, viewportHeight = 27f)
        .path(
            fill = SolidColor(Color.Black),
            stroke = SolidColor(Color.Black),
            strokeLineWidth = 2f,
            strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
        ) {
            moveTo(6.5f, 4.5f)
            lineTo(20.5f, 13.5f)
            lineTo(6.5f, 22.5f)
            close()
        }
        .build()
}
