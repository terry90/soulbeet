package org.soulbeet.app.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** [value] beside its [label], or under it where a word of either would be broken. */
@Composable
internal fun BesideOrUnder(
    labelWidth: Dp,
    label: @Composable () -> Unit,
    value: @Composable () -> Unit,
    modifier: Modifier = Modifier,
) {
    Layout(contents = listOf(label, value), modifier = modifier) { (names, values), constraints ->
        val name = names.single()
        val said = values.single()
        val width = constraints.maxWidth
        val side = labelWidth.roundToPx()
        val gap = 16.dp.roundToPx()
        val free = constraints.copy(minWidth = 0, minHeight = 0)
        val isUnder = name.minIntrinsicWidth(Constraints.Infinity) > side ||
            said.minIntrinsicWidth(Constraints.Infinity) > width - side - gap
        val first = name.measure(if (isUnder) free else free.copy(minWidth = side, maxWidth = side))
        val second = said.measure(Constraints.fixedWidth(if (isUnder) width else width - side - gap))
        val below = if (isUnder) first.height + 2.dp.roundToPx() else 0
        layout(width, if (isUnder) below + second.height else maxOf(first.height, second.height)) {
            first.placeRelative(0, 0)
            second.placeRelative(if (isUnder) 0 else side + gap, below)
        }
    }
}
