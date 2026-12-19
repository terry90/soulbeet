package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

internal val MiniPlayerGap = 14.dp

internal fun PaddingValues.tabListPadding(top: Dp = 12.dp): PaddingValues {
    val overlay = calculateBottomPadding()
    return PaddingValues(
        start = 16.dp,
        end = 16.dp,
        top = top,
        bottom = if (overlay > 0.dp) overlay + MiniPlayerGap else 24.dp,
    )
}
