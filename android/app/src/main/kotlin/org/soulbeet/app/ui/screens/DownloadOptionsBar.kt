package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ChevronRight
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.FollowPresses
import org.soulbeet.app.ui.components.pressHeldMs
import org.soulbeet.core.FfiPickAction
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickResult
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.SourcePickHandleInterface

/** Why the bar offers what it does. Nothing when that is plain to see. */
@Composable
internal fun BarWords(view: FfiPickView, @StringRes held: Int?, result: FocusRequester) {
    val why = held?.let { stringResource(it) }
    when (val bar = view.bar) {
        is FfiPickBar.Result -> {
            val isHeld = bar.result.run { retry > 0u || otherSource > 0u }
            ResultWords(bar.result, why.takeIf { isHeld }, result)
        }
        is FfiPickBar.Choose -> {
            val said = when {
                bar.folderMissing && !view.isEmpty -> stringResource(R.string.search_no_folder_download)
                why != null -> why
                bar.nameServices && !view.isEmpty -> bar.services.joinToString()
                else -> null
            }
            said?.let { Reason(it) }
        }
    }
}

/** The one thing to do next. */
@Composable
internal fun BarButtons(
    view: FfiPickView,
    pick: SourcePickHandleInterface,
    isHeld: Boolean,
    onCancel: () -> Unit,
    onViewTransfers: () -> Unit,
) {
    val sending = view.sending
    // The buttons follow each other in one place, and the second tap of a double tap must do nothing.
    FollowPresses()
    val takesPress = { action: FfiPickAction -> pick.takesPress(action, pressHeldMs()) }
    when (val bar = view.bar) {
        is FfiPickBar.Result -> {
            val result = bar.result
            val hasButton = result.retry > 0u || result.otherSource > 0u
            BarActions(hasLink = hasButton && result.transfers) {
                if (result.retry > 0u) {
                    val songs = result.retry.toInt()
                    BarButton(
                        label = stringResource(R.string.search_retry_n, songs.toString()),
                        others = upTo(songs).map { stringResource(R.string.search_retry_n, it.toString()) },
                        isMain = true,
                        isReady = result.wait == null,
                        isBusy = sending,
                        isHeld = isHeld,
                        takesPress = { takesPress(FfiPickAction.RETRY) },
                        onClick = pick::retry,
                    )
                }
                if (result.otherSource > 0u) {
                    BarButton(
                        label = stringResource(R.string.search_choose_other_source),
                        isMain = result.retry == 0u,
                        isHeld = isHeld || sending,
                        takesPress = { takesPress(FfiPickAction.OTHER_SOURCE) },
                        onClick = pick::chooseOtherSource,
                    )
                }
                if (result.transfers) {
                    val isTaken = { takesPress(FfiPickAction.VIEW_TRANSFERS) }
                    if (hasButton) {
                        ViewTransfers { if (isTaken()) onViewTransfers() }
                    } else {
                        BarButton(stringResource(R.string.search_view_transfers), isMain = true, isTaken, onViewTransfers)
                    }
                }
            }
        }
        is FfiPickBar.Choose -> BarActions(hasLink = false) {
            if (view.isEmpty) {
                BarButton(
                    label = stringResource(R.string.android_search_search_again),
                    isMain = true,
                    isHeld = isHeld,
                    takesPress = { takesPress(FfiPickAction.SEARCH_AGAIN) },
                    onClick = pick::searchAgain,
                )
            } else {
                val songs = bar.songs.toInt()
                val none = stringResource(R.string.search_download_aria)
                BarButton(
                    label = if (songs == 0) none else stringResource(R.string.search_download_n, songs),
                    others = upTo(songs).map { stringResource(R.string.search_download_n, it) } + none,
                    isMain = true,
                    isReady = songs > 0 && !bar.folderMissing,
                    isBusy = sending,
                    isHeld = isHeld,
                    icon = Icons.Outlined.Download,
                    takesPress = { takesPress(FfiPickAction.DOWNLOAD) },
                    onClick = pick::download,
                )
            }
            if (view.otherSource != null) {
                BarButton(
                    label = stringResource(R.string.modal_cancel),
                    isMain = false,
                    // It would not call back what is on its way.
                    isHeld = sending,
                    takesPress = { takesPress(FfiPickAction.CANCEL) },
                    onClick = onCancel,
                )
            }
        }
    }
}

/** The search is over and there is no source to choose from. */
private val FfiPickView.isEmpty get() = nothingFound || noAnswer != null && !searching

/** A locked button takes the touch for itself and tells nobody, so this looks before it does. */
private fun Modifier.onTap(action: () -> Unit) = pointerInput(Unit) {
    awaitEachGesture {
        awaitFirstDown(requireUnconsumed = false)
        if (waitForUpOrCancellation(PointerEventPass.Initial) != null) action()
    }
}

/** Every number a button may show from now on, so that it never changes its width. */
private fun upTo(songs: Int) = 1..songs.coerceAtLeast(9)

@Composable
private fun Reason(text: String) {
    Text(text = text, style = pickText(13, 19f), color = LocalSoulbeetColors.current.textSecondary)
}

@Composable
private fun ResultWords(result: FfiPickResult, whyHeld: String?, focus: FocusRequester) {
    val words = resultHeading(result)
    val announced = "$words. ${resultReasons(result, withWait = false)}"
    Text(
        text = words,
        style = pickText(17, 22f, FontWeight.SemiBold).copy(letterSpacing = (-0.015).em),
        color = LocalSoulbeetColors.current.textPrimary,
        modifier = Modifier
            .padding(bottom = 2.dp)
            .focusRequester(focus)
            .focusable()
            .semantics {
                heading()
                liveRegion = LiveRegionMode.Polite
                contentDescription = announced
            },
    )
    Reason(listOfNotNull(resultReasons(result, withWait = true), whyHeld).joinToString(" "))
}

@Composable
private fun BarButton(
    label: String,
    isMain: Boolean,
    /** Told of every press, also of one while the button is locked. */
    takesPress: () -> Boolean,
    onClick: () -> Unit,
    /** What else it says at another time. It is as wide as the longest of all. */
    others: List<String> = emptyList(),
    isReady: Boolean = true,
    isBusy: Boolean = false,
    /** It waits for something else, as for the server. */
    isHeld: Boolean = false,
    icon: ImageVector? = null,
) {
    val colors = LocalSoulbeetColors.current
    val isWaiting = isHeld && !isBusy
    val container = if (isMain && isReady) colors.leafSolid else colors.surfaceHighest
    val content = when {
        !isReady -> colors.textMuted
        isMain -> colors.leafInk
        else -> colors.textPrimary
    }
    val working = stringResource(R.string.android_common_starting)
    val isOpen = isReady && !isWaiting
    Button(
        // It keeps its colours, and the focus, while it works.
        onClick = { if (takesPress() && !isBusy) onClick() },
        enabled = isOpen,
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(container, content, container, content),
        border = if (isMain) null else BorderStroke(1.dp, colors.borderDefault),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
        modifier = Modifier
            .heightIn(min = 48.dp)
            .alpha(if (isWaiting) 0.5f else 1f)
            .then(if (isOpen) Modifier else Modifier.onTap { takesPress() }),
    ) {
        ChangingWords(
            words = others,
            showing = if (isBusy) working else label,
            working = working.takeIf { others.isNotEmpty() },
            style = pickText(15, 20f, FontWeight.SemiBold).copy(textAlign = TextAlign.Center),
            icon = icon,
        )
    }
}

@Composable
internal fun ViewTransfers(onClick: () -> Unit) {
    val color = LocalSoulbeetColors.current.textSecondary
    TextButton(
        onClick = onClick,
        shape = SoulbeetShapes.sm,
        contentPadding = PaddingValues(0.dp),
        modifier = Modifier.heightIn(min = 48.dp),
    ) {
        Text(
            text = stringResource(R.string.search_view_transfers),
            style = pickText(15, 20f, FontWeight.Medium),
            color = color,
            softWrap = false,
        )
        Icon(
            imageVector = Icons.Outlined.ChevronRight,
            contentDescription = null,
            tint = color,
            modifier = Modifier
                .padding(start = 2.dp)
                .hangs(end = 6.dp)
                .size(18.dp),
        )
    }
}

/** The buttons share a line where their words fit, and the link stands beside them, else below all. */
@Composable
private fun BarActions(hasLink: Boolean, content: @Composable () -> Unit) {
    Layout(content) { items, constraints ->
        val width = constraints.maxWidth
        val gap = 8.dp.roundToPx()
        val buttons = if (hasLink) items.dropLast(1) else items
        val link = items.last().takeIf { hasLink }
        val natural = buttons.map { it.maxIntrinsicWidth(Constraints.Infinity) }
        val linkWidth = link?.maxIntrinsicWidth(Constraints.Infinity) ?: 0
        val linkRoom = linkWidth + 16.dp.roundToPx()
        val spare = width - natural.sum() - gap * (buttons.size - 1)
        val isBeside = link != null && spare >= linkRoom
        val free = if (isBeside) spare - linkRoom else spare
        val fits = free >= 0
        val placed = buttons.mapIndexed { nth, button ->
            button.measure(Constraints.fixedWidth(if (fits) natural[nth] + free / buttons.size else width))
        }
        val placedLink = link?.measure(Constraints.fixedWidth(if (isBeside) linkWidth else width))
        val row = placed.maxOf { it.height }
        val column = if (fits) row else placed.sumOf { it.height } + gap * (placed.size - 1)
        val height = if (isBeside || placedLink == null) column else column + placedLink.height
        layout(width, height) {
            var x = 0
            var y = 0
            for (button in placed) {
                button.placeRelative(x, y)
                if (fits) x += button.width + gap else y += button.height + gap
            }
            placedLink?.placeRelative(
                x = if (isBeside) width - linkWidth else 0,
                y = if (isBeside) (row - placedLink.height) / 2 else column,
            )
        }
    }
}
