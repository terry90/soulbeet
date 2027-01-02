package org.soulbeet.app.tv

import androidx.compose.foundation.background
import androidx.compose.foundation.basicMarquee
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Cast
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Equalizer
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.isFavoritesName
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.PlaySign
import org.soulbeet.app.ui.components.PlaySignIcon
import org.soulbeet.app.ui.components.PlayTriangle
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.localizedMixTitle
import org.soulbeet.media.MediaPlaybackUiState

@Composable
internal fun TvHome(
    state: AppUiState,
    playlists: List<TvCard>,
    mixes: List<TvCard>,
    remote: TvHandoff?,
    interacted: Boolean,
    onInteract: () -> Unit,
    onTransfer: () -> Unit,
    onNowPlaying: () -> Unit,
    onPlay: (TvCard) -> Unit,
    onRetry: () -> Unit,
    onSignIn: () -> Unit,
) {
    val needsSignIn = state.needsSignIn && !state.config.offlineOnly
    val split = remote != null || !state.playback.currentTrackId.isNullOrBlank()
    val first = playlists.firstOrNull() ?: mixes.firstOrNull()
    val side = remember { FocusRequester() }
    val topRow = remember { FocusRequester() }
    var selected by rememberSaveable { mutableStateOf<String?>(null) }
    // Restore by ID even if sync reordered a shelf while Now Playing was open.
    val target = remember(selected, playlists, mixes, split, remote != null, interacted) {
        when {
            remote != null && !interacted -> null
            selected == null && split -> null
            playlists.any { it.id == selected } || mixes.any { it.id == selected } -> selected
            else -> first?.id
        }
    }

    BoxWithConstraints(
        Modifier.fillMaxSize().onPreviewKeyEvent {
            onInteract()
            false
        },
    ) {
        val margin = maxWidth * 0.052f
        val rowWidth = maxWidth - margin
        val sideWidth = maxWidth / 3
        val cardWidth = maxHeight * if (split) 0.276f else 0.235f
        Column(
            Modifier.fillMaxSize().padding(
                start = margin - 6.dp,
                top = maxHeight * 0.155f,
                bottom = maxHeight * 0.066f,
            ),
        ) {
            Row(Modifier.fillMaxWidth().weight(1f)) {
                if (split) {
                    LaunchedEffect(target) { if (target == null) side.requestFocusIfPresent() }
                    TvPreview(
                        state.playback,
                        remote,
                        onClick = {
                            onInteract()
                            selected = null
                            if (remote != null) onTransfer() else onNowPlaying()
                        },
                        modifier = Modifier.width(sideWidth).fillMaxHeight().padding(end = sideWidth * 0.08f),
                        action = Modifier.focusRequester(side)
                            .onFocusChanged { if (it.isFocused) selected = null }
                            .focusProperties { if (first != null) right = topRow },
                    )
                }
                if (first == null) {
                    EmptyShelves(
                        busy = !needsSignIn && (state.isSyncing || state.isCompletingInitialSync),
                        focusRetry = !split,
                        needsSignIn = needsSignIn,
                        onRetry = if (needsSignIn) onSignIn else onRetry,
                    )
                } else {
                    val playlistId = state.activePlayingPlaylistId ?: FAVORITES_CARD.takeIf {
                        state.playback.isPlaying && isFavoritesName(state.playback.sourceLabel.orEmpty())
                    }
                    val mixSlug = state.activePlayingMixSlug
                    val current = remember(playlists, mixes, playlistId, mixSlug) {
                        // A contextual mix can appear instead of its backing playlist.
                        when {
                            playlistId != null && (playlists.any { it.id == playlistId } ||
                                mixes.any { it.id == playlistId }) -> playlistId
                            mixSlug != null -> mixes.firstOrNull { it.sleeve == mixSlug }?.id
                            else -> null
                        }
                    }
                    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                        for ((index, cards) in listOf(playlists, mixes).withIndex()) {
                            if (cards.isEmpty()) continue
                            key(index) {
                                val isMix = index == 1
                                val top = !isMix || playlists.isEmpty()
                                TvShelf(
                                    cards = cards,
                                    isMix = isMix,
                                    cardWidth = cardWidth,
                                    target = target,
                                    left = if (split) side else FocusRequester.Default,
                                    onFocus = { selected = it.id },
                                    activeId = current,
                                    onClick = { card, playing ->
                                        onInteract()
                                        selected = card.id
                                        if (playing) onNowPlaying() else onPlay(card)
                                    },
                                    modifier = Modifier.weight(if (isMix) 1f else 1.17f)
                                        .then(if (top) Modifier.focusRequester(topRow) else Modifier),
                                )
                            }
                        }
                    }
                }
            }
            val connected = state.connectState?.connected == true
            var reconnecting by remember(connected, state.config.offlineOnly) { mutableStateOf(false) }
            LaunchedEffect(connected, state.config.offlineOnly) {
                if (!connected && !state.config.offlineOnly) {
                    delay(5_000)
                    reconnecting = true
                }
            }
            if (needsSignIn && first != null) {
                Row(
                    Modifier.width(rowWidth - margin),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    TvAction(stringResource(R.string.android_onboarding_sign_in), onSignIn)
                    Text(
                        stringResource(R.string.errors_session_expired),
                        style = LocalSoulbeetTypography.current.body,
                        color = LocalSoulbeetColors.current.textPrimary,
                    )
                }
            } else if (!needsSignIn && !split && (connected || reconnecting)) {
                val colors = LocalSoulbeetColors.current
                Row(
                    Modifier.width(rowWidth - margin).padding(start = 6.dp, top = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(Icons.Filled.Cast, null, Modifier.size(19.dp), tint = colors.leafText)
                    Text(
                        if (connected) stringResource(R.string.android_tv_control_hint, state.config.deviceName)
                        else stringResource(R.string.android_tv_connect_unavailable),
                        style = LocalSoulbeetTypography.current.body,
                        color = colors.textSecondary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
private fun TvShelf(
    cards: List<TvCard>,
    isMix: Boolean,
    cardWidth: Dp,
    target: String?,
    left: FocusRequester,
    onFocus: (TvCard) -> Unit,
    activeId: String?,
    onClick: (TvCard, Boolean) -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val list = rememberLazyListState()
    val index = remember(cards, target) { cards.indexOfFirst { it.id == target } }
    // The full-width shelf becomes narrower when the first track starts.
    LaunchedEffect(cards, cardWidth, index >= 0) {
        if (index >= 0 && list.layoutInfo.visibleItemsInfo.none { it.index == index }) {
            list.scrollToItem(index)
        }
    }
    Column(modifier, verticalArrangement = Arrangement.Center) {
        Row(
            Modifier.fillMaxWidth().padding(start = 6.dp, end = 50.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(if (isMix) R.string.android_tv_mixes else R.string.android_home_your_playlists),
                Modifier.weight(1f).semantics { heading() },
                style = type.titleLg.copy(fontSize = 21.sp, lineHeight = 26.sp),
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (index >= 0 && cards.size > 1) {
                Text("${index + 1} / ${cards.size}", style = type.monoSm, color = colors.textSecondary)
                if (index < cards.lastIndex) {
                    Icon(Icons.Filled.ChevronRight, null, Modifier.size(18.dp), tint = colors.textSecondary)
                }
            }
        }
        Spacer(Modifier.height(5.dp))
        LazyRow(
            state = list,
            contentPadding = PaddingValues(end = 44.dp),
            modifier = Modifier.fillMaxWidth().weight(1f, fill = false),
            horizontalArrangement = Arrangement.spacedBy(if (cardWidth > 140.dp) 8.dp else 4.dp),
        ) {
            itemsIndexed(cards, key = { _, card -> card.id }) { i, card ->
                val focus = remember { FocusRequester() }
                LaunchedEffect(target == card.id) { if (target == card.id) focus.requestFocusIfPresent() }
                val playing = card.id == activeId
                TvTile(
                    card = card,
                    width = cardWidth,
                    height = if (isMix) cardWidth * 0.78f else cardWidth,
                    playing = playing,
                    onClick = { onClick(card, playing) },
                    modifier = Modifier.focusRequester(focus)
                        .focusProperties { if (i == 0) this.left = left }
                        .onFocusChanged { if (it.isFocused) onFocus(card) },
                )
            }
        }
    }
}

@Composable
private fun TvTile(
    card: TvCard,
    width: Dp,
    height: Dp,
    playing: Boolean,
    onClick: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var focused by remember { mutableStateOf(false) }
    val title = card.mix?.localizedMixTitle() ?: card.title
    val label = stringResource(if (playing) R.string.android_tv_now_playing else R.string.android_common_play)
    Column(
        modifier.width(width + 12.dp).onFocusChanged { focused = it.isFocused }
            .clickable(onClickLabel = label, role = Role.Button, onClick = onClick),
    ) {
        Box(
            Modifier.fillMaxWidth().weight(1f, fill = false)
                .border(3.dp, if (focused) colors.leafText else Color.Transparent, RoundedCornerShape(14.dp))
                .padding(6.dp),
        ) {
            val cover = Modifier.fillMaxWidth().height(height).clip(SoulbeetShapes.sm)
            if (card.id == FAVORITES_CARD) {
                Box(cover.background(colors.accentSurface), contentAlignment = Alignment.Center) {
                    Icon(Icons.Filled.Favorite, null, Modifier.size(width * 0.36f), tint = colors.accentText)
                }
            } else {
                TvCover(card.coverArtId, cover, sleeve = card.sleeve, title = title, playlist = true, playing = playing)
            }
            if (focused || playing) {
                Box(
                    Modifier.align(Alignment.BottomEnd).padding(7.dp).size(31.dp)
                        .background(if (focused) colors.leafSolid else colors.canvas, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    val ink = if (focused) colors.leafInk else colors.leafText
                    if (playing) {
                        Icon(Icons.Filled.Equalizer, null, Modifier.size(21.dp), tint = ink)
                    } else {
                        PlaySignIcon(PlaySign.PLAY, 16.dp, ink)
                    }
                }
            }
        }
        Text(
            title,
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp)
                .then(if (focused) Modifier.basicMarquee() else Modifier),
            style = type.titleMd.copy(fontSize = 16.sp, lineHeight = 20.sp),
            color = if (focused) colors.leafText else colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun TvPreview(
    playback: MediaPlaybackUiState,
    remote: TvHandoff?,
    onClick: () -> Unit,
    modifier: Modifier,
    action: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val title = (remote?.title ?: playback.title).ifBlank { stringResource(R.string.android_common_untitled_track) }
    Column(modifier, verticalArrangement = Arrangement.Center) {
        TvCover(
            coverArtId = if (remote != null) remote.coverArtId else playback.coverArtId,
            modifier = Modifier.padding(start = 6.dp).weight(1f, fill = false)
                .widthIn(max = 238.dp).aspectRatio(1f).clip(SoulbeetShapes.md),
            title = title,
            hero = true,
        )
        Column(Modifier.padding(start = 6.dp, top = 12.dp)) {
            Text(
                title,
                style = type.display,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                remote?.artist ?: playback.artist,
                style = type.titleMd,
                color = colors.textSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Row(
                Modifier.widthIn(max = if (remote != null) Dp.Infinity else 238.dp)
                    .fillMaxWidth().padding(top = 11.dp, bottom = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (remote != null) {
                    Icon(Icons.Filled.PhoneAndroid, null, Modifier.size(17.dp), tint = colors.leafText)
                    Text(
                        stringResource(R.string.android_tv_playing_on, remote.deviceName),
                        style = type.body,
                        color = colors.leafText,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                } else {
                    val elapsed = remember(playback.positionMs / 1_000L) { FormattingUtils.formatDurationMs(playback.positionMs) }
                    Text(elapsed, style = type.monoSm, color = colors.textSecondary)
                    TvProgress(playback.positionMs, playback.durationMs, Modifier.weight(1f).height(4.dp))
                    if (playback.durationMs > 0) {
                        val total = remember(playback.durationMs) { FormattingUtils.formatDurationMs(playback.durationMs) }
                        Text(total, style = type.monoSm, color = colors.textSecondary)
                    }
                }
            }
        }
        TvAction(
            label = stringResource(if (remote != null) R.string.android_tv_play_here else R.string.android_tv_now_playing),
            icon = if (remote != null) PlayTriangle else Icons.Filled.Equalizer,
            onClick = onClick,
            modifier = action,
        )
    }
}

@Composable
internal fun TvAction(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
) {
    val colors = LocalSoulbeetColors.current
    var focused by remember { mutableStateOf(false) }
    val tint = if (focused) colors.leafInk else colors.leafText
    Row(
        modifier.onFocusChanged { focused = it.isFocused }
            .border(2.dp, if (focused) colors.textPrimary else Color.Transparent, CircleShape)
            .padding(5.dp)
            .clip(CircleShape)
            .background(if (focused) colors.leafSolid else colors.leafSurface)
            .clickable(role = Role.Button, onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = 18.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp, Alignment.CenterHorizontally),
    ) {
        if (icon != null) Icon(icon, null, Modifier.size(20.dp), tint = tint)
        Text(
            label,
            style = LocalSoulbeetTypography.current.titleMd.copy(fontSize = 16.sp, lineHeight = 20.sp),
            color = tint,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun EmptyShelves(busy: Boolean, focusRetry: Boolean, needsSignIn: Boolean, onRetry: () -> Unit) {
    val focus = remember { FocusRequester() }
    Column(
        Modifier.fillMaxSize().padding(horizontal = 30.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(14.dp, Alignment.CenterVertically),
    ) {
        Text(
            stringResource(
                when {
                    needsSignIn -> R.string.errors_session_expired
                    busy -> R.string.android_home_syncing_library
                    else -> R.string.android_tv_empty
                },
            ),
            style = LocalSoulbeetTypography.current.titleMd,
            color = LocalSoulbeetColors.current.textSecondary,
        )
        if (!busy) {
            val label = if (needsSignIn) R.string.android_onboarding_sign_in else R.string.android_common_retry
            TvAction(stringResource(label), onRetry, Modifier.focusRequester(focus))
            LaunchedEffect(focusRetry) { if (focusRetry) focus.requestFocusIfPresent() }
        }
    }
}
