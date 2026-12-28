package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.toRect
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.StateFlow
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.LyricsSync
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

private val FadeAbove = 12.dp
private val FadeBelow = 24.dp
private val LineEdge = 4.dp

/** A line of two rows between the soft edges. */
@Composable
internal fun lowestLyrics(): Dp {
    val row = with(LocalDensity.current) { LocalSoulbeetTypography.current.titleMd.lineHeight.toDp() }
    return maxOf(96.dp, row * 2 + LineEdge * 2 + FadeAbove + FadeBelow)
}

/** The words of the song in the place [modifier] gives them. They begin on the line of that place. */
@Composable
internal fun PlayerLyrics(
    state: AppUiState,
    playbackPositionMs: StateFlow<Long>,
    onSeekTo: (Long) -> Unit,
    onFetchLyrics: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val lyrics = state.lyricsData
    val signIn = state.needsSignIn && lyrics?.lines.isNullOrEmpty()
    val listState = rememberLazyListState()
    val positionMs by playbackPositionMs.collectAsStateWithLifecycle()

    val activeIndex = remember(lyrics, positionMs) {
        if (lyrics != null && lyrics.synced) {
            LyricsSync.findActiveLyricIndex(lyrics.lines, positionMs, lyrics.offsetMs)
        } else {
            -1
        }
    }

    Box(modifier.testTag("NowPlayingLyrics")) {
        when {
            state.isFetchingLyrics && !signIn -> CircularProgressIndicator(
                color = colors.leafSolid,
                modifier = Modifier.align(Alignment.Center),
            )

            lyrics == null || lyrics.lines.isEmpty() -> BoxWithConstraints {
                val compact = maxHeight < 220.dp
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(vertical = if (compact) 6.dp else 24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    Text(
                        text = when {
                            signIn && state.config.offlineOnly -> stringResource(R.string.discover_offline_only_active)
                            signIn -> stringResource(R.string.errors_session_expired)
                            state.lyricsError != null -> state.lyricsError
                            state.lyricsFetched -> stringResource(R.string.android_lyrics_not_found)
                            else -> stringResource(R.string.android_lyrics_none_saved)
                        },
                        style = if (compact) type.bodySm.copy(fontSize = 12.sp, lineHeight = 15.sp) else type.body,
                        color = colors.textSecondary,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(if (compact) 4.dp else 12.dp))
                    OutlinedButton(
                        onClick = onFetchLyrics,
                        enabled = !state.config.offlineOnly,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        modifier = Modifier.heightIn(min = 48.dp).testTag("LyricsAction"),
                    ) {
                        Text(
                            text = stringResource(
                                when {
                                    signIn -> R.string.android_onboarding_sign_in
                                    state.lyricsFetched -> R.string.android_common_try_again
                                    else -> R.string.android_lyrics_fetch
                                },
                            ),
                            style = type.body,
                            color = colors.leafText,
                        )
                    }
                }
            }

            else -> BoxWithConstraints {
                val density = LocalDensity.current
                val measurer = rememberTextMeasurer()
                val sung = lyrics.lines.getOrNull(activeIndex)?.text
                val sungHeight = remember(sung, density, constraints.maxWidth) {
                    val rows = sung?.let { measurer.measure(it, type.titleMd, constraints = Constraints(maxWidth = constraints.maxWidth)) }
                    with(density) { rows?.size?.height?.toDp() ?: 0.dp } + LineEdge * 2
                }
                // Every row of the line that is sung stays between the soft edges, however low the box is.
                val room = (maxHeight - FadeAbove - sungHeight).coerceAtLeast(0.dp)
                val fadeBelow = minOf(room, FadeBelow)
                val above = minOf(room - fadeBelow, maxHeight / 4)
                LaunchedEffect(activeIndex, above) {
                    if (activeIndex >= 0) {
                        listState.animateScrollToItem(activeIndex, -with(density) { above.roundToPx() })
                    }
                }
                LazyColumn(
                    state = listState,
                    contentPadding = PaddingValues(top = FadeAbove, bottom = FadeBelow),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                    modifier = Modifier.fillMaxSize().softEdges({ FadeAbove }, { fadeBelow }),
                ) {
                    itemsIndexed(lyrics.lines) { idx, line ->
                        val isActive = idx == activeIndex
                        val isPast = activeIndex >= 0 && idx < activeIndex
                        val textColor = when {
                            isActive -> colors.leafText
                            isPast -> colors.textMuted
                            else -> colors.textSecondary
                        }
                        Text(
                            text = line.text,
                            style = if (isActive) type.titleMd else type.body,
                            color = textColor,
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(SoulbeetShapes.sm)
                                .clickable(enabled = line.startMs != null) {
                                    line.startMs?.let { onSeekTo(it) }
                                }
                                .padding(vertical = LineEdge),
                        )
                    }
                }
            }
        }
    }
}

/** Fades the lower edge of a part that scrolls while there is more below. */
@Composable
internal fun Modifier.fadesWhereMoreFollows(scroll: ScrollState): Modifier {
    val density = LocalDensity.current
    return softEdges({ 0.dp }, { with(density) { minOf((scroll.maxValue - scroll.value).toDp(), 16.dp) } })
}

/** What scrolls out fades away, so that no line is cut through its letters. */
private fun Modifier.softEdges(above: () -> Dp, below: () -> Dp): Modifier = drawWithContent {
    val top = above().toPx() / size.height
    val bottom = 1f - below().toPx() / size.height
    if (top <= 0f && bottom >= 1f) {
        drawContent()
        return@drawWithContent
    }
    drawIntoCanvas { canvas ->
        canvas.saveLayer(size.toRect(), Paint())
        drawContent()
        drawRect(
            brush = Brush.verticalGradient(
                0f to Color.Transparent,
                top.coerceAtMost(0.5f) to Color.Black,
                bottom.coerceAtLeast(0.5f) to Color.Black,
                1f to Color.Transparent,
            ),
            blendMode = BlendMode.DstIn,
        )
        canvas.restore()
    }
}
