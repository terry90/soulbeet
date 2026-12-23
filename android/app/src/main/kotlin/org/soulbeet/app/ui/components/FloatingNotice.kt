package org.soulbeet.app.ui.components

import android.view.WindowManager.LayoutParams
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlin.math.roundToInt
import org.soulbeet.app.UiNotice
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography

/** A sheet's anchor moves while opening. Keep feedback anchored to the window instead. */
internal class NoticePosition(private val topInset: Int, private val left: Int? = null) : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ) = IntOffset(left ?: ((windowSize.width - popupContentSize.width) / 2), topInset)
}

@Composable
internal fun FloatingNotice(notice: UiNotice?, onDismiss: () -> Unit) = FloatingNotice(notice, null, onDismiss)

/** [below] is where another notice stands, in the window. [onTap] tells of the tap that closes it. */
@Composable
internal fun FloatingNotice(
    notice: UiNotice?,
    below: State<Rect?>?,
    onDismiss: () -> Unit,
    onTap: () -> Unit = {},
) {
    // When sheets are stacked, only the front window should show and announce the message.
    if (notice == null || notice.message.isBlank() || !LocalWindowInfo.current.isWindowFocused) return

    val density = LocalDensity.current
    // It has the edges of what stands there, also when that is gone.
    val lowest = remember(notice) { arrayOf(Rect.Zero) }
    below?.value?.let { if (it.bottom > lowest[0].bottom) lowest[0] = it }
    val edges = lowest[0].takeIf { it != Rect.Zero }
    // 8 dp below it, 10 of them its own margin.
    val under = edges?.let { it.bottom.roundToInt() - with(density) { 2.dp.roundToPx() } } ?: 0
    val topInset = maxOf(WindowInsets.safeDrawing.getTop(density), under)
    val left = edges?.left?.roundToInt()
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    // A quick confirmation must let the very next tap through, even on a short screen.
    val flags = LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH or
        if (notice.isError || notice.action != null) 0 else LayoutParams.FLAG_NOT_TOUCHABLE
    Popup(
        popupPositionProvider = remember(topInset, left) { NoticePosition(topInset, left) },
        properties = PopupProperties(flags = flags, dismissOnBackPress = false),
        onDismissRequest = onDismiss,
    ) {
        val arrival = remember(notice) { Animatable(0f) }
        LaunchedEffect(notice) { arrival.animateTo(1f, tween(160)) }
        val textScale = LocalDensity.current.fontScale.coerceAtLeast(1f)
        val screen = LocalConfiguration.current.screenHeightDp.dp
        Surface(
            modifier = Modifier
                .then(
                    if (edges == null) Modifier.padding(horizontal = 16.dp).widthIn(max = 340.dp * textScale)
                    else Modifier.width(with(density) { edges.width.toDp() }),
                )
                .padding(vertical = 10.dp)
                .heightIn(max = if (notice.isError) screen / 3 else screen * 2 / 3)
                .graphicsLayer {
                    alpha = arrival.value
                    translationY = -8.dp.toPx() * (1f - arrival.value)
                }
                .semantics { liveRegion = LiveRegionMode.Polite },
            shape = RoundedCornerShape(22.dp),
            color = colors.textPrimary,
            shadowElevation = 6.dp,
        ) {
            val interaction = if (!notice.isError) Modifier else {
                Modifier.clickable {
                    onTap()
                    onDismiss()
                }.verticalScroll(key(notice) { rememberScrollState() })
            }
            // An action brings its own room at the start, see WordsAndButton.
            val isInset = notice.isConfirmation || notice.isError || notice.action != null
            Row(
                modifier = interaction.padding(start = if (isInset) 12.dp else 16.dp, end = 16.dp, top = 10.dp, bottom = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(9.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (notice.isConfirmation) {
                    Box(Modifier.size(21.dp).background(colors.leafSolid, CircleShape), contentAlignment = Alignment.Center) {
                        Icon(Icons.Filled.Check, null, Modifier.size(16.dp), tint = colors.leafInk)
                    }
                } else if (notice.isError) {
                    Icon(Icons.Filled.ErrorOutline, null, Modifier.size(21.dp), tint = colors.crimsonSolid)
                }
                val action = notice.action
                val words = @Composable { modifier: Modifier ->
                    Text(
                        text = notice.message,
                        modifier = modifier,
                        style = type.body,
                        fontWeight = FontWeight.SemiBold,
                        color = colors.canvas,
                        maxLines = if (notice.isConfirmation && !notice.isError) 2 else Int.MAX_VALUE,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (action == null) {
                    words(Modifier.weight(1f, fill = false))
                } else {
                    WordsAndButton(
                        modifier = Modifier.weight(1f, fill = false),
                        words = { words(Modifier.verticalScroll(key(notice) { rememberScrollState() })) },
                    ) {
                        TextButton(
                            onClick = {
                                onDismiss()
                                action.run()
                            },
                            colors = ButtonDefaults.textButtonColors(contentColor = colors.canvas),
                            modifier = Modifier.heightIn(min = 48.dp),
                        ) {
                            Text(action.label, style = type.body, fontWeight = FontWeight.SemiBold, textDecoration = TextDecoration.Underline)
                        }
                    }
                }
            }
        }
    }
}

/** Side by side where both are whole on one line, else the button below, so that it never takes room from the words. */
@Composable
private fun WordsAndButton(modifier: Modifier, words: @Composable () -> Unit, button: @Composable () -> Unit) {
    Layout(contents = listOf(words, button), modifier = modifier) { (text, action), constraints ->
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val gap = 9.dp.roundToPx()
        val press = action.single().measure(loose)
        if (text.single().maxIntrinsicWidth(Constraints.Infinity) + gap + press.width <= loose.maxWidth) {
            val said = text.single().measure(loose.offset(horizontal = -gap - press.width))
            val height = maxOf(said.height, press.height)
            layout(said.width + gap + press.width, height) {
                said.placeRelative(0, (height - said.height) / 2)
                press.placeRelative(said.width + gap, (height - press.height) / 2)
            }
        } else {
            // For even room around the ink, the button's own space reaches into the padding at the end and below.
            val start = 3.5.dp.roundToPx()
            val top = 2.dp.roundToPx()
            val intoEnd = 12.dp.roundToPx()
            val intoBottom = 10.dp.roundToPx()
            val said = text.single().measure(loose.offset(-start, intoBottom - top - press.height))
            val width = maxOf(start + said.width, press.width - intoEnd)
            layout(width, top + said.height + press.height - intoBottom) {
                said.placeRelative(start, top)
                press.placeRelative(width - press.width + intoEnd, top + said.height)
            }
        }
    }
}
