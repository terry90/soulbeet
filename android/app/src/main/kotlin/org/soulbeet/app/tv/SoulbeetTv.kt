package org.soulbeet.app.tv

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.MixSleeveBackdrop
import org.soulbeet.app.ui.components.MixSleeveLayout
import org.soulbeet.app.ui.components.SoulbeetPixelLogo
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.SoulbeetMediaRepository

private val LocalTvTint = staticCompositionLocalOf<((Color) -> Unit)?> { null }

@Composable
internal fun TvCover(
    coverArtId: String?,
    modifier: Modifier = Modifier,
    sleeve: String? = null,
    title: String = "",
    playlist: Boolean = false,
    hero: Boolean = false,
    playing: Boolean = false,
) {
    if (sleeve != null) {
        MixSleeveBackdrop(slug = sleeve, isActive = playing, layout = MixSleeveLayout.SQUARE, modifier = modifier)
        return
    }
    BoxWithConstraints(modifier) {
        TrackArtwork(
            coverArtId = coverArtId,
            artAuthority = CoverArtContentProvider.authorityFor(LocalContext.current),
            fallbackTitle = title,
            size = maxWidth,
            shape = RectangleShape,
            showBorder = false,
            fallbackKind = if (playlist) ArtworkFallbackKind.PLAYLIST else ArtworkFallbackKind.TRACK,
            onArtworkTint = if (hero) LocalTvTint.current else null,
        )
    }
}

@OptIn(ExperimentalComposeUiApi::class)
@Composable
internal fun SoulbeetTv(viewModel: MainViewModel) {
    val state by viewModel.uiState.collectAsStateWithLifecycle()
    val input = LocalInputModeManager.current
    LaunchedEffect(input) { input.requestInputMode(InputMode.Keyboard) }
    KeepTvOn(state.playback.tvPlaybackActive)
    SoulbeetTheme(oledMode = state.config.oledMode) {
        val colors = LocalSoulbeetColors.current
        val remote = if (state.showNowPlayingSheet) null else state.tvHandoff
        val tint = remember(remote?.coverArtId ?: state.playback.coverArtId) { mutableStateOf(Color.Transparent) }
        val updateTint = remember(tint) { { color: Color -> tint.value = color } }
        CompositionLocalProvider(LocalTvTint provides updateTint) {
            Box(
                Modifier.fillMaxSize().background(colors.canvas).drawBehind {
                    if (tint.value != Color.Transparent) {
                        drawRect(
                            Brush.radialGradient(
                                listOf(tint.value.copy(alpha = 0.32f), Color.Transparent),
                                center = Offset(size.width * 0.09f, size.height * 0.17f),
                                radius = size.width * 0.56f,
                            ),
                        )
                    }
                },
            ) {
                when {
                    state.isBooting || state.isCompletingInitialSync -> CircularProgressIndicator(
                        modifier = Modifier.align(Alignment.Center),
                        color = colors.leafSolid,
                    )
                    !state.config.isConfigured || state.signingBackIn -> TvPairing(viewModel, state)
                    else -> TvSession(viewModel, state, remote)
                }
                val home = state.config.isConfigured && !state.isBooting &&
                    !state.isCompletingInitialSync && !state.showNowPlayingSheet && !state.signingBackIn
                TvHeader(state.config.deviceName, if (home) viewModel::disconnectSession else null)
            }
        }
    }
}

/** A TV counts only the remote as use. Without this it starts its screensaver and then turns off under the music. */
@Composable
internal fun KeepTvOn(playing: Boolean) {
    val view = LocalView.current
    DisposableEffect(view, playing) {
        view.keepScreenOn = playing
        onDispose { view.keepScreenOn = false }
    }
}

@Composable
internal fun TvHeader(deviceName: String, onDisconnect: (() -> Unit)?) {
    val type = LocalSoulbeetTypography.current
    val colors = LocalSoulbeetColors.current
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 48.dp, vertical = 26.dp),
        horizontalArrangement = Arrangement.spacedBy(9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        SoulbeetPixelLogo(size = 29.dp)
        Text(
            text = stringResource(R.string.app_name),
            modifier = Modifier.weight(1f),
            style = type.titleLg.copy(fontSize = 21.sp),
            color = colors.textPrimary,
            maxLines = 1,
        )
        TvDevice(deviceName, onDisconnect)
    }
}

@Composable
private fun TvSession(viewModel: MainViewModel, state: AppUiState, remote: TvHandoff?) {
    val colors = LocalSoulbeetColors.current
    val saved = rememberSaveableStateHolder()
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val pb = state.playback
    val context = LocalContext.current
    val failed = stringResource(R.string.android_tv_play_failed)
    var feedback by remember { mutableStateOf<String?>(null) }
    var transferring by remember { mutableStateOf(false) }
    var browsing by rememberSaveable { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val player = remember(scope) { TvCardPlayer(scope) }
    fun playbackFailed() {
        viewModel.setShowNowPlayingSheet(false)
        feedback = failed
    }
    LaunchedEffect(lifecycle, viewModel) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            try {
                viewModel.tvConnectEvents.collect { event ->
                    feedback = event.message
                    if (event.loadedQueue) player.cancel()
                    if (event.opensPlayer(browsing, transferring)) {
                        viewModel.setShowNowPlayingSheet(true)
                    }
                    if (event.transfer || event.failed) transferring = false
                }
            } finally {
                transferring = false
                if (player.loading) {
                    player.cancel()
                    viewModel.setShowNowPlayingSheet(false)
                }
            }
        }
    }
    LaunchedEffect(feedback) {
        if (feedback != null) {
            delay(4_000)
            feedback = null
        }
    }
    val notice = pb.notice as? PlaybackNotice.Failed
    val failure = notice?.let { stringResource(it.label) }
    LaunchedEffect(notice) {
        when {
            notice == null -> Unit
            pb.currentTrackId == null -> playbackFailed()
            // The player shows it with the song.
            !state.showNowPlayingSheet -> feedback = failure
        }
    }
    LaunchedEffect(context) {
        SoulbeetMediaRepository.shared.skippedToSaved.collect { song ->
            feedback = context.getString(song.message, song.title)
        }
    }
    val loading = state.showNowPlayingSheet && (player.loading || pb.currentTrackId == null)
    LaunchedEffect(loading) {
        if (loading) {
            delay(15_000)
            player.cancel()
            playbackFailed()
        }
    }
    BackHandler(enabled = state.showNowPlayingSheet || transferring) {
        browsing = true
        player.cancel()
        transferring = false
        viewModel.setShowNowPlayingSheet(false)
    }
    Box(Modifier.fillMaxSize()) {
        when {
            loading -> CircularProgressIndicator(Modifier.align(Alignment.Center), color = colors.leafSolid)
            state.showNowPlayingSheet -> TvPlayer(
                state,
                onPrevious = viewModel::skipPrevious,
                onToggle = viewModel::togglePlayPause,
                onRecover = viewModel::recoverPlayback,
                onNext = viewModel::skipNext,
            )
            else -> saved.SaveableStateProvider("browse") {
                val favorites = stringResource(R.string.android_library_cat_starred)
                    .takeIf { state.starredTracks.isNotEmpty() }
                val library = remember(state.playlists, state.contextualMixes, favorites) {
                    tvLibrary(state.playlists, state.contextualMixes, favorites)
                }
                TvHome(
                    state = state,
                    playlists = library.playlists,
                    mixes = library.mixes,
                    remote = remote,
                    interacted = browsing,
                    onInteract = { browsing = true },
                    onTransfer = {
                        if (remote != null && !transferring) {
                            transferring = true
                            viewModel.playOnTv(remote)
                        }
                    },
                    onNowPlaying = { viewModel.setShowNowPlayingSheet(true) },
                    onPlay = { card ->
                        if (!transferring) {
                            viewModel.setShowNowPlayingSheet(true)
                            player.play(card, viewModel::playLocalTvCard) { mix ->
                                if (state.config.offlineOnly) {
                                    playbackFailed()
                                } else {
                                    viewModel.playFetchedMix(mix, state.config) { _, _ -> playbackFailed() }
                                }
                            }
                        }
                    },
                    onRetry = { viewModel.triggerManualSync() },
                    onSignIn = viewModel::signInAgain,
                )
            }
        }
        if (transferring) {
            CircularProgressIndicator(Modifier.align(Alignment.TopCenter).padding(top = 28.dp).size(24.dp), color = colors.leafSolid)
        }
        feedback?.let { text ->
            Text(
                text,
                Modifier.align(if (state.showNowPlayingSheet) Alignment.BottomStart else Alignment.TopCenter)
                    .padding(horizontal = 52.dp, vertical = 21.dp)
                    .background(colors.surface, SoulbeetShapes.sm)
                    .padding(horizontal = 12.dp, vertical = 6.dp)
                    .semantics { liveRegion = LiveRegionMode.Polite },
                color = colors.leafText,
                style = LocalSoulbeetTypography.current.body,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
