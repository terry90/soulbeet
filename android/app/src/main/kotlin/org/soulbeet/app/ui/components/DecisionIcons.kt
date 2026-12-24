package org.soulbeet.app.ui.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

/** Icons drawn with the paths of the website. */
internal object DecisionIcons {
    private const val HEART = "M19 14c1.49 -1.46 3 -3.21 3 -5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0 -3 0.5 -4.5 2c-1.5 -1.5 -2.74 -2 -4.5 -2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"

    val Drop = icon("Drop", "M17 14V2", "M9 18.12L10 14H4.17a2 2 0 0 1 -1.92 -2.56l2.33 -8A2 2 0 0 1 6.5 2H20a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-2.76a2 2 0 0 0 -1.79 1.11L12 22a3.13 3.13 0 0 1 -3 -3.88Z")
    val Heart = icon("Heart", HEART)
    val HeartFilled = icon("HeartFilled", HEART, filled = true)
    val Keep = icon("Keep", "M20 6L9 17l-5 -5", width = 2.5f)
    val AddToLibrary = icon("AddToLibrary", "M5 12h14", "M12 5v14")
    val Remove = icon(
        "Remove",
        "M3 6h18",
        "M19 6v14c0 1 -1 2 -2 2H7c-1 0 -2 -1 -2 -2V6",
        "M8 6V4c0 -1 1 -2 2 -2h4c1 0 2 1 2 2v2",
        "M10 11v6",
        "M14 11v6",
    )
    val ListMusic = icon(
        "ListMusic",
        "M21 15V6",
        "M18.5 18a2.5 2.5 0 1 0 0 -5a2.5 2.5 0 0 0 0 5Z",
        "M12 12H3",
        "M16 6H3",
        "M12 18H3",
    )
    val Radio = icon(
        "Radio",
        "M4.9 19.1C1 15.2 1 8.8 4.9 4.9",
        "M7.8 16.2c-2.3 -2.3 -2.3 -6.1 0 -8.5",
        "M10 12a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z",
        "M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5",
        "M19.1 4.9C23 8.8 23 15.1 19.1 19",
    )
    val Skip = icon("Skip", "M5 4L15 12L5 20Z", "M19 5v14")
    val Sparkles = icon(
        "Sparkles",
        "M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135 -1.582a0.5 0.5 0 0 1 0 -0.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582 -6.135a0.5 0.5 0 0 1 0.963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a0.5 0.5 0 0 1 0 0.964L15.5 14.063a2 2 0 0 0 -1.437 1.437l-1.582 6.135a0.5 0.5 0 0 1 -0.963 0Z",
        "M20 3v4",
        "M22 5h-4",
        "M4 17v2",
        "M5 18H3",
    )

    private fun icon(name: String, vararg paths: String, width: Float = 1.75f, filled: Boolean = false): ImageVector {
        val ink = SolidColor(Color.Black)
        val builder = ImageVector.Builder(
            name = "Soulbeet.$name",
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f,
        )
        for (path in paths) {
            builder.addPath(
                pathData = addPathNodes(path),
                fill = if (filled) ink else null,
                stroke = ink,
                strokeLineWidth = width,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            )
        }
        return builder.build()
    }
}
