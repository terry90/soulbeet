package org.soulbeet.app.ui.components

import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset

/** Reaches over what is around it, so a large target takes no more room than what is seen of it. */
internal fun Modifier.reachesOver(
    start: Dp = 0.dp,
    end: Dp = 0.dp,
    vertical: Dp = 0.dp,
) = layout { measurable, constraints ->
    val (left, y) = start.roundToPx() to vertical.roundToPx()
    val sides = left + end.roundToPx()
    val placeable = measurable.measure(constraints.offset(sides, 2 * y))
    layout(placeable.width - sides, placeable.height - 2 * y) { placeable.placeRelative(-left, -y) }
}
