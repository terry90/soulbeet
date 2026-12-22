package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ChevronRight
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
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
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickResult
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.SourcePickHandleInterface

/** The bar with the one thing to do next. */
@Composable
internal fun DownloadOptionsBar(
    view: FfiPickView,
    pick: SourcePickHandleInterface,
    connected: Boolean,
    onCancel: () -> Unit,
    onViewTransfers: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val sending = view.sending
    Surface(color = colors.surfaceHigh) {
        Column {
            HorizontalDivider(color = colors.borderDefault)
            Column(
                Modifier
                    .navigationBarsPadding()
                    .padding(horizontal = PageSide, vertical = 12.dp),
            ) {
                when (val bar = view.bar) {
                    is FfiPickBar.Result -> {
                        val result = bar.result
                        ResultText(result)
                        val hasButton = result.retry > 0u || result.otherSource > 0u
                        BarActions(hasLink = hasButton && result.transfers) {
                            if (result.retry > 0u) {
                                BarButton(
                                    label = stringResource(R.string.search_retry_n, result.retry.toString()),
                                    isMain = true,
                                    isReady = result.wait == null,
                                    isBusy = sending,
                                    isHeld = !connected,
                                    onClick = pick::retry,
                                )
                            }
                            if (result.otherSource > 0u) {
                                BarButton(
                                    label = stringResource(R.string.search_choose_other_source),
                                    isMain = result.retry == 0u,
                                    isHeld = !connected || sending,
                                    onClick = pick::chooseOtherSource,
                                )
                            }
                            if (result.transfers) {
                                val label = stringResource(R.string.search_view_transfers)
                                if (hasButton) {
                                    ViewTransfers(onViewTransfers)
                                } else {
                                    BarButton(label, isMain = true, onClick = onViewTransfers)
                                }
                            }
                        }
                    }
                    is FfiPickBar.Choose -> {
                        when {
                            view.nothingFound -> {}
                            bar.folderMissing -> Reason(stringResource(R.string.search_no_folder_download))
                            bar.nameServices -> Reason(bar.services.joinToString())
                        }
                        BarActions(hasLink = false) {
                            if (view.nothingFound) {
                                BarButton(
                                    label = stringResource(R.string.android_search_search_again),
                                    isMain = true,
                                    isHeld = !connected,
                                    onClick = pick::searchAgain,
                                )
                            } else {
                                val songs = bar.songs.toInt()
                                BarButton(
                                    label = when (songs) {
                                        0 -> stringResource(R.string.search_download_aria)
                                        else -> stringResource(R.string.search_download_n, songs)
                                    },
                                    isMain = true,
                                    isReady = songs > 0 && !bar.folderMissing,
                                    isBusy = sending,
                                    isHeld = !connected,
                                    isDownload = true,
                                    onClick = pick::download,
                                )
                            }
                            if (view.otherSource != null) {
                                BarButton(
                                    label = stringResource(R.string.modal_cancel),
                                    isMain = false,
                                    isHeld = sending,
                                    onClick = onCancel,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Reason(text: String) {
    Text(
        text = text,
        style = pickText(13, 19f),
        color = LocalSoulbeetColors.current.textSecondary,
        modifier = Modifier.padding(bottom = 12.dp),
    )
}

@Composable
private fun ResultText(result: FfiPickResult) {
    val words = resultHeading(result)
    val announced = "$words. ${resultReasons(result, withWait = false)}"
    Text(
        text = words,
        style = pickText(17, 22f, FontWeight.SemiBold).copy(letterSpacing = (-0.015).em),
        color = LocalSoulbeetColors.current.textPrimary,
        modifier = Modifier
            .padding(bottom = 2.dp)
            .semantics {
                heading()
                liveRegion = LiveRegionMode.Polite
                contentDescription = announced
            },
    )
    Reason(resultReasons(result, withWait = true))
}

@Composable
private fun BarButton(
    label: String,
    isMain: Boolean,
    isReady: Boolean = true,
    isBusy: Boolean = false,
    /** It waits for something else, as for the server. */
    isHeld: Boolean = false,
    isDownload: Boolean = false,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val isWaiting = isHeld && !isBusy
    val container = if (isMain && isReady) colors.leafSolid else colors.surfaceHighest
    val content = when {
        !isReady -> colors.textMuted
        isMain -> colors.leafInk
        else -> colors.textPrimary
    }
    Button(
        // It keeps its colours, and the focus, while it works.
        onClick = { if (!isBusy) onClick() },
        enabled = isReady && !isWaiting,
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(container, content, container, content),
        border = if (isMain) null else BorderStroke(1.dp, colors.borderDefault),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
        modifier = Modifier
            .heightIn(min = 48.dp)
            .alpha(if (isWaiting) 0.5f else 1f),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (isBusy) {
                CircularProgressIndicator(Modifier.size(16.dp), content, 2.dp, Color.Transparent)
            } else if (isDownload) {
                Icon(Icons.Outlined.Download, contentDescription = null, modifier = Modifier.size(18.dp))
            }
            Text(
                text = if (isBusy) stringResource(R.string.android_common_starting) else label,
                style = pickText(15, 20f, FontWeight.SemiBold),
                textAlign = TextAlign.Center,
            )
        }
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

/** The buttons share a line where their words fit. The link stands beside a single one, else below all. */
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
        val isBeside = link != null && buttons.size == 1 && natural.first() + linkRoom <= width
        val free = width - natural.sum() - gap * (buttons.size - 1) - if (isBeside) linkRoom else 0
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
