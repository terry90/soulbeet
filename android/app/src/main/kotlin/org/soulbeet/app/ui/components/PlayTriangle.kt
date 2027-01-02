package org.soulbeet.app.ui.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.unit.dp

/** Same centered outline as in the other players. The filled area balances at (12,12). */
internal val PlayTriangle: ImageVector by lazy {
    ImageVector.Builder("PlayTriangle", defaultWidth = 18.dp, defaultHeight = 18.dp, viewportWidth = 24f, viewportHeight = 24f)
        .path(fill = SolidColor(Color.Black)) {
            moveTo(6.43f, 4.7f)
            quadTo(6.43f, 2.45f, 8.43f, 3.55f)
            lineTo(21.03f, 10.77f)
            quadTo(23.08f, 12f, 21.03f, 13.23f)
            lineTo(8.43f, 20.45f)
            quadTo(6.43f, 21.55f, 6.43f, 19.3f)
            close()
        }
        .build()
}
