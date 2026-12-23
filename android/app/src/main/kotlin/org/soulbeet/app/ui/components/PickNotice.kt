package org.soulbeet.app.ui.components

import android.view.WindowManager.LayoutParams
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlinx.coroutines.delay
import org.soulbeet.app.PickNotice
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.screens.ViewTransfers
import org.soulbeet.app.ui.screens.noticeWords
import org.soulbeet.app.ui.screens.pickText

private const val SHOWN_MS = 7_000L

/** The time of a message goes on while something else is in front of it. */
@Composable
internal fun PickNoticeTime(notice: PickNotice?, onOver: () -> Unit) {
    val accessibility = LocalAccessibilityManager.current
    LaunchedEffect(notice) {
        if (notice == null) return@LaunchedEffect
        delay(accessibility?.calculateRecommendedTimeoutMillis(SHOWN_MS, containsControls = true) ?: SHOWN_MS)
        onOver()
    }
}

/** What became of a download, with the way to it. */
@Composable
internal fun PickNoticeCard(
    notice: PickNotice,
    onViewTransfers: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val isFine = notice is PickNotice.Queued
    val hasTransfers = isFine || (notice as? PickNotice.Missing)?.result?.transfers == true
    val (words, detail) = noticeWords(notice)
    Surface(
        shape = SoulbeetShapes.md,
        color = colors.surfaceHigh,
        border = BorderStroke(1.dp, if (isFine) colors.leafSolid.copy(alpha = 0.4f) else colors.borderDefault),
        shadowElevation = 6.dp,
        modifier = modifier.widthIn(max = 448.dp).fillMaxWidth(),
    ) {
        Row(Modifier.padding(start = 14.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.padding(top = 13.dp).size(20.dp), contentAlignment = Alignment.Center) {
                if (isFine) {
                    Box(Modifier.size(20.dp).background(colors.leafSurface, SoulbeetShapes.full))
                    Icon(Icons.Filled.Check, null, Modifier.size(14.dp), tint = colors.leafText)
                } else {
                    Icon(Icons.Outlined.ErrorOutline, null, Modifier.size(20.dp), tint = colors.textSecondary)
                }
            }
            Column(Modifier.weight(1f).padding(top = 13.dp)) {
                Column(Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }) {
                    Text(words, style = pickText(14, 20f, FontWeight.Medium), color = colors.textPrimary)
                    detail?.let { Text(it, style = pickText(13, 19f), color = colors.textSecondary) }
                }
                if (hasTransfers) {
                    ViewTransfers {
                        onDismiss()
                        onViewTransfers()
                    }
                } else {
                    Spacer(Modifier.height(13.dp))
                }
            }
            IconButton(onClick = onDismiss, modifier = Modifier.size(48.dp)) {
                Icon(
                    imageVector = Icons.Outlined.Close,
                    contentDescription = stringResource(R.string.search_dismiss_notice),
                    tint = colors.textSecondary,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}

/** The same over the sheet that is in front. */
@Composable
internal fun PickNoticePopup(notice: PickNotice?, onViewTransfers: () -> Unit, onDismiss: () -> Unit) {
    if (notice == null || !LocalWindowInfo.current.isWindowFocused) return
    val density = LocalDensity.current
    val bottom = WindowInsets.safeDrawing.getBottom(density) + with(density) { 16.dp.roundToPx() }
    Popup(
        popupPositionProvider = remember(bottom) { AtBottom(bottom) },
        properties = PopupProperties(flags = LayoutParams.FLAG_NOT_FOCUSABLE, dismissOnBackPress = false),
    ) {
        PickNoticeCard(notice, onViewTransfers, onDismiss, Modifier.padding(horizontal = 16.dp))
    }
}

private class AtBottom(private val inset: Int) : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ) = IntOffset((windowSize.width - popupContentSize.width) / 2, windowSize.height - popupContentSize.height - inset)
}
