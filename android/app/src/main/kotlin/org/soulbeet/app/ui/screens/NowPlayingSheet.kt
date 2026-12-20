package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.automirrored.filled.QueueMusic
import androidx.compose.material.icons.automirrored.filled.VolumeDown
import androidx.compose.material.icons.automirrored.filled.VolumeOff
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.AllInclusive
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.Cast
import androidx.compose.material.icons.filled.CastConnected
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Lyrics
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Radio
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Repeat
import androidx.compose.material.icons.filled.RepeatOne
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material.icons.filled.SwapHoriz
import androidx.compose.material.icons.outlined.Bedtime
import androidx.compose.material.icons.outlined.FavoriteBorder
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.common.Player
import kotlinx.coroutines.flow.StateFlow
import org.soulbeet.app.AppUiState
import org.soulbeet.app.QueueTrack
import org.soulbeet.app.R
import org.soulbeet.app.hasTransferableContent
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.LyricsSync
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.DiscoveryCurationRow
import org.soulbeet.app.ui.components.PlaybackDeviceLabel
import org.soulbeet.app.ui.components.PlaybackSeekBar
import org.soulbeet.app.ui.components.devicePlatformIcon
import org.soulbeet.app.ui.components.SheetNoticeBanner
import org.soulbeet.app.ui.components.SoulbeetSliderThumb
import org.soulbeet.app.ui.components.SoulbeetSliderTrack
import org.soulbeet.app.ui.components.StarStrip
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.UndoDropSnackbar
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.ENDLESS_FEEL_ADVENTUROUS
import org.soulbeet.media.ENDLESS_FEEL_BALANCED
import org.soulbeet.media.ENDLESS_FEEL_TIGHT
import kotlin.math.roundToInt

@Composable
internal fun localizedDevicePlatformLabel(platform: FfiDevicePlatform): String =
    when (platform) {
        FfiDevicePlatform.DESKTOP -> stringResource(R.string.android_connect_platform_desktop)
        FfiDevicePlatform.WEB -> stringResource(R.string.android_connect_platform_web)
        FfiDevicePlatform.ANDROID -> "Android"
        FfiDevicePlatform.ANDROID_AUTO -> "Android Auto"
    }

internal fun devicePlatformLabel(platform: FfiDevicePlatform): String =
    when (platform) {
        FfiDevicePlatform.DESKTOP -> "Desktop"
        FfiDevicePlatform.WEB -> "Web"
        FfiDevicePlatform.ANDROID -> "Android"
        FfiDevicePlatform.ANDROID_AUTO -> "Android Auto"
    }

/** Largest artwork edge (dp) in the single-column player. */
internal const val NOW_PLAYING_MAX_ARTWORK_DP = 300f

/** Largest artwork edge (dp) in the square and side-by-side players. */
internal const val NOW_PLAYING_TWO_PANE_MAX_ARTWORK_DP = 480f

/** Smallest viewport width (dp) for the square and side-by-side layouts. */
internal const val NOW_PLAYING_WIDE_MIN_WIDTH_DP = 560f

/** How [NowPlayingSheet] arranges the artwork and the controls. */
internal enum class NowPlayingLayoutMode {
    /** Artwork over the details, controls below: normal phones and portrait tablets. */
    Column,

    /**
     * Artwork next to the track info on top, controls across the full width below, with a
     * big transport row: square and near-square screens (Unihertz Titan 2 at about 594x570dp,
     * open book-style foldables). A single column is too short there, and controls in half
     * the width are too small to hit at a glance.
     */
    Square,

    /** Artwork on the left, controls on the right: phones in landscape, landscape tablets. */
    SideBySide,
}

/** Picks the [NowPlayingLayoutMode] for a viewport of the given size. */
internal fun nowPlayingLayoutMode(viewportWidthDp: Float, viewportHeightDp: Float): NowPlayingLayoutMode =
    when {
        viewportWidthDp < NOW_PLAYING_WIDE_MIN_WIDTH_DP -> NowPlayingLayoutMode.Column
        viewportWidthDp >= viewportHeightDp * 1.25f -> NowPlayingLayoutMode.SideBySide
        viewportWidthDp >= viewportHeightDp * 0.8f -> NowPlayingLayoutMode.Square
        else -> NowPlayingLayoutMode.Column
    }

/**
 * Computes the square artwork edge length (in dp) that fits inside the artwork slot
 * of [NowPlayingSheet] without ever overflowing it.
 */
internal fun computeNowPlayingArtworkSizeDp(
    availableWidthDp: Float,
    availableHeightDp: Float,
    isPendingDiscovery: Boolean,
    maxSizeDp: Float = NOW_PLAYING_MAX_ARTWORK_DP,
): Float {
    val previewOverheadDp = if (isPendingDiscovery) 34f else 0f
    val verticalPaddingDp = 12f
    val usableHeight = (availableHeightDp - previewOverheadDp - verticalPaddingDp).coerceAtLeast(0f)
    return minOf(availableWidthDp.coerceAtLeast(0f), usableHeight, maxSizeDp)
}

/**
 * Stacks [art], [details] and [actions]. Measure the controls first and use spare height
 * for artwork. On short screens keep each group together at the initial scroll position.
 * A `Column` cannot do this: `weight` does not work inside a vertical scroll.
 */
@Composable
private fun ArtworkOverDetailsLayout(
    viewportHeight: Dp,
    minArtHeight: Dp,
    keepActionsTogether: Boolean,
    art: @Composable () -> Unit,
    details: @Composable () -> Unit,
    actions: @Composable () -> Unit,
    modifier: Modifier = Modifier,
) {
    Layout(
        content = {
            Box(propagateMinConstraints = true) { art() }
            Box(propagateMinConstraints = true) { details() }
            Box(propagateMinConstraints = true) { actions() }
        },
        modifier = modifier,
    ) { measurables, constraints ->
        val width = constraints.maxWidth
        val fullWidth = Constraints(minWidth = width, maxWidth = width)
        val detailsPlaceable = measurables[1].measure(fullWidth)
        val actionRow = measurables[2].measure(fullWidth)
        val viewport = viewportHeight.roundToPx()
        val minimum = minArtHeight.roundToPx()
        val aboveActions = viewport - detailsPlaceable.height
        val artHeight = when {
            !keepActionsTogether -> (aboveActions - actionRow.height).coerceAtLeast(minimum)
            aboveActions - actionRow.height >= minimum -> aboveActions - actionRow.height
            aboveActions >= minimum -> aboveActions
            else -> maxOf(viewport, minimum)
        }
        // Short screens put text beside the cover. Let the row grow for larger fonts.
        val artPlaceable = measurables[0].measure(
            Constraints(minWidth = width, maxWidth = width, minHeight = artHeight),
        )
        val actionTop = artPlaceable.height + detailsPlaceable.height
        // At the end of the scroll, the seek and rating controls can fill one page.
        val controlsHeight = detailsPlaceable.height + actionRow.height
        val extra = if (keepActionsTogether && actionTop + actionRow.height > viewport) {
            (viewport - controlsHeight).coerceAtLeast(0)
        } else 0
        layout(width, actionTop + actionRow.height + extra) {
            artPlaceable.place(0, 0)
            detailsPlaceable.place(0, artPlaceable.height)
            actionRow.place(0, actionTop + extra / 2)
        }
    }
}

@Composable
internal fun PlayerSheetSystemBars() {
    // The sheet has its own window. Its dark canvas needs light system icons
    // even when Android is using a light theme.
    val sheetView = LocalView.current
    LaunchedEffect(sheetView) {
        val window = (sheetView.parent as? DialogWindowProvider)?.window ?: return@LaunchedEffect
        WindowCompat.getInsetsController(window, sheetView).apply {
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }
    }
}

/**
 * Full-Screen Draggable Now Playing Sheet with thumb-zone ergonomics, adaptive radial artwork glow
 * (pure Compose `Brush.radialGradient`, zero heavy blur), swipe-to-skip artwork, tappable codec
 * telemetry pill, context-aware Discovery vs Library curation row, and expandable Synced Karaoke
 * Lyrics + Connect Devices + Up Next Queue sheets.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NowPlayingSheet(
    state: AppUiState,
    playbackPositionMs: StateFlow<Long>,
    artAuthority: String,
    onDismiss: () -> Unit,
    onTogglePlayPause: () -> Unit,
    onSkipNext: () -> Unit,
    onSkipPrevious: () -> Unit,
    onSeekTo: (Long) -> Unit,
    onToggleShuffle: () -> Unit,
    onCycleRepeat: () -> Unit,
    onKeepDiscovery: () -> Unit,
    onDropDiscovery: () -> Unit,
    onStarToggle: () -> Unit,
    onRate: (Int) -> Unit,
    onRequestLibraryRemoval: () -> Unit,
    onAddToPlaylist: () -> Unit,
    onShareTrack: () -> Unit,
    onStartRadio: () -> Unit,
    onClickPlayingFrom: () -> Unit,
    onClickTitleOrAlbum: () -> Unit,
    onClickArtist: () -> Unit,
    onToggleLyrics: () -> Unit,
    onFetchLyrics: () -> Unit,
    onOpenQueue: () -> Unit,
    onDismissQueue: () -> Unit,
    onPlayQueueIndex: (Int) -> Unit,
    onRemoveQueueIndex: (Int) -> Unit,
    onMoveQueueItem: (fromIndex: Int, toIndex: Int) -> Unit,
    onClearQueue: () -> Unit,
    onSetEndlessEnabled: (Boolean) -> Unit = {},
    onSetEndlessFeel: (String) -> Unit = {},
    onRefreshEndless: () -> Unit = {},
    onPromoteEndlessItem: (Int) -> Unit = {},
    onOpenConnect: () -> Unit,
    onClaimActiveDevice: () -> Unit,
    onSetRemoteVolume: (Float) -> Unit,
    onToggleRemoteMute: () -> Unit,
    onUndoPendingDrop: () -> Unit,
    onDismissNotice: () -> Unit = {},
    onSelectSleepTimerMinutes: (Int) -> Unit = {},
    onSelectSleepTimerEndOfTrack: () -> Unit = {},
    onExtendSleepTimerMinutes: (Int) -> Unit = {},
    onCancelSleepTimer: () -> Unit = {},
    onOpenTrackSoundProfile: ((signalChainSummary: String) -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val haptics = LocalHapticFeedback.current
    val pb = state.effectivePlayback
    val controlledDevice = state.controlledDevice
    val isRemote = state.isRemoteControlling
    val effectiveShuffle = state.effectiveShuffleEnabled
    val effectiveRepeat = state.effectiveRepeatMode
    val effectiveQueue = state.effectiveQueueTracks
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    var showCodecInfo by remember(pb.currentTrackId) { mutableStateOf(false) }
    var showPreviewInfo by remember(pb.currentTrackId) { mutableStateOf(false) }
    var showSleepTimerSheet by remember { mutableStateOf(false) }
    val sleepTimer = state.playback.sleepTimer

    val activeTrackId = pb.currentTrackId
    val trackDetails = state.effectiveTrackDetails?.takeIf { activeTrackId != null && it.id == activeTrackId }
    val discoveryInfo = state.effectiveDiscoveryInfo?.takeIf { activeTrackId != null && it.songId == activeTrackId }

    // A remote snapshot does not report the other player's output format.
    val codecBadge = if (isRemote) {
        trackDetails?.suffix?.uppercase() ?: stringResource(R.string.android_player_audio_fallback)
    } else remember(trackDetails, pb.audioQualityProfile) {
        FormattingUtils.formatCodecBadge(
            suffix = trackDetails?.suffix,
            bitRateKbps = trackDetails?.bitRate,
            profile = pb.audioQualityProfile,
        )
    }
    val reasonPill = remember(discoveryInfo) {
        FormattingUtils.parseDiscoveryReason(discoveryInfo?.reasonJson)
    }
    val expiryPill = remember(discoveryInfo) {
        FormattingUtils.formatExpiryCountdown(discoveryInfo?.expiresAt)
    }
    val signalSourceDesc = stringResource(
        if (pb.isOfflineCached) {
            R.string.android_player_source_offline_cache
        } else {
            R.string.android_player_source_direct_stream
        },
    )
    val signalOrigFmt = trackDetails?.suffix?.uppercase()
        ?: stringResource(R.string.android_player_audio_fallback)
    val signalOrigBitrate = trackDetails?.bitRate?.let {
        stringResource(R.string.android_player_bitrate_kbps, it)
    } ?: stringResource(R.string.android_player_bitrate_variable)
    val signalChainText = stringResource(
        R.string.android_player_signal_chain,
        codecBadge,
        signalOrigFmt,
        signalOrigBitrate,
        signalSourceDesc,
    )

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        modifier = Modifier.fillMaxSize(),
        sheetState = sheetState,
        sheetMaxWidth = Dp.Unspecified,
        shape = RectangleShape,
        dragHandle = null,
        containerColor = colors.canvas,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
        contentWindowInsets = { WindowInsets(0, 0, 0, 0) },
    ) {
        PlayerSheetSystemBars()
        val glowColor = if (pb.isPendingDiscovery) {
            colors.accentGlow.copy(alpha = 0.22f)
        } else {
            colors.leafGlow.copy(alpha = 0.16f)
        }
        val midGlowColor = colors.surfaceLow.copy(alpha = 0.45f)
        val baseCanvasColor = colors.canvas

        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .drawWithCache {
                    val radialGlow = Brush.radialGradient(
                        colors = listOf(
                            glowColor,
                            midGlowColor,
                            baseCanvasColor,
                        ),
                        center = Offset(size.width * 0.5f, size.height * 0.25f),
                        radius = size.maxDimension * 0.65f,
                    )
                    onDrawBehind {
                        drawRect(brush = radialGlow)
                    }
                }
                .statusBarsPadding()
                .navigationBarsPadding()
                .displayCutoutPadding(),
        ) {
            val viewportHeight = maxHeight
            val layoutMode = nowPlayingLayoutMode(maxWidth.value, viewportHeight.value)
            val isCompact = viewportHeight < 700.dp || isRemote
            val sectionGap = when {
                layoutMode == NowPlayingLayoutMode.SideBySide && viewportHeight < 360.dp -> 2.dp
                isCompact -> 6.dp
                else -> 10.dp
            }
            // Square screens put the transport row across the full width: make it big enough
            // to hit at a glance (in a car mount, for example).
            val bigTransport = layoutMode == NowPlayingLayoutMode.Square
            val playButtonSize = when {
                bigTransport -> 80.dp
                isCompact -> 58.dp
                else -> 64.dp
            }
            val playIconSize = if (bigTransport) 40.dp else 32.dp
            val skipButtonSize = if (bigTransport) 64.dp else 48.dp
            val skipIconSize = if (bigTransport) 40.dp else 30.dp
            val sideButtonSize = if (bigTransport) 56.dp else 44.dp
            val sideIconSize = if (bigTransport) 30.dp else 24.dp
            val starButtonSize = if (isCompact) 38.dp else 42.dp

            val landscape = layoutMode == NowPlayingLayoutMode.SideBySide
            // Leave room to scroll past the seek bar, even when controlling a remote device.
            val scrollRemoteControls = isRemote && (landscape || viewportHeight < 420.dp)
            // The device and volume rows take about 100 dp on remote players.
            // Reserve enough height for the cover, track details and both rows of actions.
            val compactHeight = if (isRemote && !scrollRemoteControls) 640.dp else 540.dp
            val artBesideTitle = !state.showLyricsPanel && !landscape &&
                (layoutMode == NowPlayingLayoutMode.Square || viewportHeight < compactHeight)

            // Preserve a full seek target and readable timestamps above the pinned buttons.
            val shortPlayer = viewportHeight < 360.dp
            val detailsUnderCover = landscape && shortPlayer && !state.showLyricsPanel
            val inlineAlbum = detailsUnderCover && pb.album.isNotBlank()
            val inlineRating = !landscape && maxWidth >= 500.dp && viewportHeight <= 480.dp
            val narrowHeader = landscape && maxWidth < 660.dp

            val header: @Composable () -> Unit = {
                // --- Top Bar: Dismiss, Playing From Context, Symmetric Spacer ---
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    IconButton(
                        onClick = onDismiss,
                        modifier = Modifier.size(48.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.KeyboardArrowDown,
                            contentDescription = stringResource(R.string.android_player_collapse_cd),
                            tint = colors.textPrimary,
                            modifier = Modifier.size(26.dp),
                        )
                    }

                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Center,
                        modifier = Modifier
                            .weight(1f)
                            .clip(SoulbeetShapes.xs)
                            .clickable(enabled = pb.currentTrackId != null || isRemote, onClick = onClickPlayingFrom)
                            .heightIn(min = 48.dp)
                            .padding(horizontal = 8.dp, vertical = 2.dp),
                    ) {
                        if (isRemote || !narrowHeader) Text(
                            text = stringResource(
                                if (isRemote) {
                                    R.string.android_player_remote_control
                                } else {
                                    R.string.android_player_playing_from
                                },
                            ).uppercase(),
                            style = type.monoXs,
                            color = if (isRemote) colors.leafText else colors.textMuted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (!isRemote) {
                            Text(
                                text = (pb.sourceLabel ?: pb.album.ifBlank { stringResource(R.string.android_player_source_library) }).uppercase(),
                                style = if (narrowHeader) type.monoXs else type.monoSm,
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }

                    if (!isRemote) {
                        if (sleepTimer.isActive) {
                            val sleepActiveCd = stringResource(
                                R.string.android_sleep_timer_active_cd,
                                sleepTimer.formatHumanRemaining(),
                            )
                            Box(
                                modifier = Modifier
                                    .heightIn(min = 48.dp)
                                    .widthIn(min = 48.dp, max = 128.dp)
                                    .clip(SoulbeetShapes.full)
                                    .clickable { showSleepTimerSheet = true }
                                    .semantics {
                                        contentDescription = sleepActiveCd
                                    },
                                contentAlignment = Alignment.CenterEnd,
                            ) {
                                Surface(
                                    color = colors.accentSurface,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f)),
                                    modifier = Modifier.height(30.dp),
                                ) {
                                    Row(
                                        modifier = Modifier.padding(horizontal = 10.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Filled.Bedtime,
                                            contentDescription = null,
                                            tint = colors.accentText,
                                            modifier = Modifier.size(14.dp),
                                        )
                                        Text(
                                            text = sleepTimer.formatCompactLabel(),
                                            style = type.monoXs,
                                            color = colors.accentText,
                                            maxLines = 1,
                                            softWrap = false,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                            }
                        } else {
                            IconButton(
                                onClick = { showSleepTimerSheet = true },
                                modifier = Modifier.size(48.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Outlined.Bedtime,
                                    contentDescription = stringResource(R.string.android_sleep_timer_title),
                                    tint = colors.textSecondary,
                                    modifier = Modifier.size(22.dp),
                                )
                            }
                        }
                    } else {
                        Spacer(modifier = Modifier.size(48.dp))
                    }
                }
            }

            val remoteDeviceRow: @Composable () -> Unit = {
                if (controlledDevice != null) {
                    Surface(
                        onClick = onOpenConnect,
                        color = Color.Transparent,
                        shape = SoulbeetShapes.md,
                        modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            PlaybackDeviceLabel(controlledDevice, pb.isPlaying, Modifier.weight(1f))
                            Surface(
                                onClick = onClaimActiveDevice,
                                color = colors.leafSolid,
                                shape = SoulbeetShapes.full,
                                modifier = Modifier.widthIn(max = 148.dp),
                            ) {
                                Text(
                                    text = stringResource(R.string.android_player_play_here),
                                    style = type.monoXs,
                                    color = colors.leafInk,
                                    maxLines = 1,
                                    softWrap = false,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 3.dp),
                                )
                            }
                        }
                    }
                }
            }

            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 20.dp, vertical = 6.dp),
            ) {
                if (!landscape) header()
                if (!scrollRemoteControls) remoteDeviceRow()

                // Keep explanations out of the small square cover and out of the scrolling
                // content, so they stay readable even after scrolling to the audio badge.
                val infoBanner: @Composable (Modifier) -> Unit = { modifier ->
                    val preview = pb.isPendingDiscovery && showPreviewInfo
                    if (preview || showCodecInfo) {
                        Surface(
                            onClick = {
                                showPreviewInfo = false
                                showCodecInfo = false
                            },
                            color = colors.surfaceHigh,
                            shape = SoulbeetShapes.sm,
                            border = BorderStroke(
                                1.dp,
                                if (preview) colors.accentText.copy(alpha = 0.4f) else colors.borderDefault,
                            ),
                            modifier = modifier.fillMaxWidth().padding(bottom = 6.dp),
                        ) {
                            Text(
                                text = if (preview) stringResource(R.string.android_player_preview_info_banner) else signalChainText,
                                style = type.monoXs,
                                color = colors.textSecondary,
                                modifier = Modifier
                                    .verticalScroll(rememberScrollState())
                                    .padding(horizontal = 10.dp, vertical = 8.dp),
                            )
                        }
                    }
                }

                // --- Artwork (with swipe-to-skip) OR Synced Lyrics ---
                val artSlot: @Composable (Modifier, Float) -> Unit = { slotModifier, maxArtworkDp ->
                    BoxWithConstraints(
                        modifier = slotModifier,
                        contentAlignment = Alignment.Center,
                    ) {
                        if (state.showLyricsPanel) {
                            SyncedLyricsPanel(
                                state = state,
                                playbackPositionMs = playbackPositionMs,
                                onSeekTo = onSeekTo,
                                onFetchLyrics = onFetchLyrics,
                                modifier = Modifier
                                    .fillMaxSize()
                                    .padding(vertical = 6.dp),
                            )
                        } else {
                            var artDragX by remember(pb.currentTrackId) { mutableFloatStateOf(0f) }
                            val artworkSize = computeNowPlayingArtworkSizeDp(
                                availableWidthDp = maxWidth.value,
                                availableHeightDp = maxHeight.value,
                                isPendingDiscovery = pb.isPendingDiscovery && !showPreviewInfo,
                                maxSizeDp = maxArtworkDp,
                            ).dp

                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .pointerInput(pb.currentTrackId) {
                                        detectHorizontalDragGestures(
                                            onDragEnd = {
                                                when {
                                                    artDragX < -120f -> onSkipNext()
                                                    artDragX > 120f -> onSkipPrevious()
                                                }
                                                artDragX = 0f
                                            },
                                            onDragCancel = { artDragX = 0f },
                                            onHorizontalDrag = { _, delta ->
                                                artDragX += delta
                                            },
                                        )
                                    },
                                contentAlignment = Alignment.Center,
                            ) {
                                Column(
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    if (artworkSize >= 56.dp) {
                                        TrackArtwork(
                                            coverArtId = pb.coverArtId,
                                            artAuthority = artAuthority,
                                            fallbackTitle = pb.title,
                                            size = artworkSize,
                                            modifier = Modifier.testTag("NowPlayingCover"),
                                            shape = SoulbeetShapes.lg,
                                        )
                                    }
                                    if (pb.isPendingDiscovery && !showPreviewInfo) {
                                        val previewCd = stringResource(R.string.android_player_preview_cd)
                                        val previewBadge = stringResource(R.string.android_player_preview).uppercase()
                                        Surface(
                                            onClick = {
                                                val next = !showPreviewInfo
                                                showPreviewInfo = next
                                                if (next) showCodecInfo = false
                                            },
                                            color = colors.accentSurface,
                                            shape = SoulbeetShapes.full,
                                            border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f)),
                                            modifier = Modifier.semantics {
                                                contentDescription = previewCd
                                            },
                                        ) {
                                            Text(
                                                text = expiryPill?.let { "$previewBadge · $it" } ?: previewBadge,
                                                style = type.monoXs,
                                                color = colors.accentText,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // --- Track details: title, artist, album, badges ---
                val album: @Composable (Modifier) -> Unit = { albumModifier ->
                    if (pb.album.isNotBlank()) {
                        Text(
                            text = pb.album,
                            style = type.bodySm,
                            color = colors.textMuted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = albumModifier
                                .clip(SoulbeetShapes.xs)
                                .clickable(enabled = pb.currentTrackId != null, onClick = onClickTitleOrAlbum),
                        )
                    }
                }
                val trackInfo: @Composable () -> Unit = {
                    // Title/Album, Artist & Discovery Reason Pill (clickable navigation)
                    Column(
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                        horizontalAlignment = if (detailsUnderCover) Alignment.CenterHorizontally else Alignment.Start,
                    ) {
                        Text(
                            text = pb.title.ifBlank {
                                stringResource(if (activeTrackId == null) R.string.android_player_nothing_playing else R.string.android_common_untitled_track)
                            },
                            style = if (shortPlayer) type.titleMd else type.titleLg,
                            color = colors.textPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier
                                .clip(SoulbeetShapes.xs)
                                .clickable(enabled = pb.currentTrackId != null, onClick = onClickTitleOrAlbum),
                        )
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = pb.artist.ifBlank {
                                    stringResource(if (activeTrackId == null) R.string.android_player_pick_track else R.string.android_common_unknown_artist)
                                },
                                style = if (shortPlayer) type.bodySm else type.body,
                                color = colors.textSecondary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier
                                    .weight(1f, fill = false)
                                    .clip(SoulbeetShapes.xs)
                                    .clickable(enabled = pb.artist.isNotBlank(), onClick = onClickArtist),
                            )
                            if (inlineAlbum) {
                                Text("·", style = type.bodySm, color = colors.textMuted)
                                album(Modifier.weight(1f, fill = false))
                            }
                            if (pb.isPendingDiscovery && state.showLyricsPanel) {
                                val previewCd = stringResource(R.string.android_player_preview_cd)
                                Surface(
                                    onClick = {
                                        val next = !showPreviewInfo
                                        showPreviewInfo = next
                                        if (next) showCodecInfo = false
                                    },
                                    color = colors.accentSurface,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f)),
                                    modifier = Modifier.semantics {
                                        contentDescription = previewCd
                                    },
                                ) {
                                    Text(
                                        text = stringResource(R.string.android_player_preview).uppercase(),
                                        style = type.monoXs,
                                        color = colors.accentText,
                                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                    )
                                }
                            }
                            if (pb.isOfflineCached) {
                                Surface(
                                    color = colors.leafSurface,
                                    shape = SoulbeetShapes.full,
                                ) {
                                    Text(
                                        text = stringResource(R.string.android_player_cached_upper),
                                        style = type.monoXs,
                                        color = colors.leafText,
                                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                    )
                                }
                            }
                        }
                        if (!inlineAlbum) album(Modifier)
                        if (!reasonPill.isNullOrBlank()) {
                            Text(
                                text = reasonPill.uppercase(),
                                style = type.monoXs,
                                color = colors.accentText,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }

                // --- Scrubber and curation rows ---
                val scrubber: @Composable () -> Unit = scrubber@{
                    if (activeTrackId == null) return@scrubber
                    NowPlayingScrubberSection(
                        trackId = activeTrackId,
                        deviceId = controlledDevice?.deviceId,
                        playbackPositionMs = playbackPositionMs,
                        durationMs = pb.durationMs,
                        bufferedPositionMs = if (isRemote) 0L else pb.bufferedPositionMs,
                        isBuffering = !isRemote && (pb.isBuffering || pb.isSeekPending),
                        codecBadge = codecBadge,
                        onToggleCodecInfo = {
                            if (onOpenTrackSoundProfile != null) {
                                showCodecInfo = false
                                showPreviewInfo = false
                                onOpenTrackSoundProfile(signalChainText)
                            } else {
                                val next = !showCodecInfo
                                showCodecInfo = next
                                if (next) showPreviewInfo = false
                            }
                        },
                        onSeekTo = onSeekTo,
                    )
                }
                val curation: @Composable () -> Unit = {
                    if (pb.currentTrackId != null) {
                        if (pb.isPendingDiscovery) {
                            Column(
                                verticalArrangement = Arrangement.spacedBy(4.dp),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                DiscoveryCurationRow(
                                    isStarred = pb.isStarred,
                                    onDrop = onDropDiscovery,
                                    onStarAndKeep = onStarToggle,
                                    onKeep = onKeepDiscovery,
                                )

                                StarStrip(
                                    rating = pb.userRating,
                                    onRate = onRate,
                                    buttonSize = starButtonSize,
                                )
                            }
                        } else {
                            val actions: @Composable (Modifier) -> Unit = { rowModifier ->
                                Row(
                                    modifier = rowModifier,
                                    horizontalArrangement = Arrangement.SpaceEvenly,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    IconButton(
                                        onClick = onRequestLibraryRemoval,
                                        modifier = Modifier.size(44.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Filled.DeleteOutline,
                                            contentDescription = stringResource(R.string.android_player_remove_library_cd),
                                            tint = colors.textMuted,
                                        )
                                    }
                                    IconButton(
                                        onClick = {
                                            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                            onStarToggle()
                                        },
                                        modifier = Modifier.size(44.dp),
                                    ) {
                                        Icon(
                                            imageVector = if (pb.isStarred) Icons.Filled.Favorite else Icons.Outlined.FavoriteBorder,
                                            contentDescription = stringResource(
                                                if (pb.isStarred) R.string.android_player_unstar_cd else R.string.android_player_star_cd,
                                            ),
                                            tint = if (pb.isStarred) colors.accentText else colors.textSecondary,
                                        )
                                    }
                                    IconButton(
                                        onClick = onAddToPlaylist,
                                        modifier = Modifier.size(44.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.AutoMirrored.Filled.PlaylistAdd,
                                            contentDescription = stringResource(R.string.android_player_add_playlist_cd),
                                            tint = colors.textSecondary,
                                        )
                                    }
                                    IconButton(
                                        onClick = onShareTrack,
                                        modifier = Modifier.size(44.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Filled.Share,
                                            contentDescription = stringResource(R.string.android_player_share_cd),
                                            tint = colors.textSecondary,
                                        )
                                    }
                                    IconButton(
                                        onClick = onStartRadio,
                                        modifier = Modifier.size(44.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Filled.Radio,
                                            contentDescription = stringResource(R.string.android_player_track_radio_cd),
                                            tint = colors.textSecondary,
                                        )
                                    }
                                }
                            }
                            val rating: @Composable () -> Unit = {
                                StarStrip(
                                    rating = pb.userRating,
                                    onRate = onRate,
                                    buttonSize = starButtonSize,
                                )
                            }
                            if (inlineRating) {
                                // A short, wide square can fit both groups without cutting a row in half.
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    actions(Modifier.weight(1f))
                                    rating()
                                }
                            } else {
                                Column(
                                    verticalArrangement = Arrangement.spacedBy(2.dp),
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    actions(Modifier.fillMaxWidth())
                                    rating()
                                }
                            }
                        }
                    }
                }

                val volumeControls: @Composable () -> Unit = {
                    RemoteVolumeControlRow(
                        volume = state.effectiveRemoteVolume,
                        muted = state.effectiveRemoteMuted,
                        onSetVolume = onSetRemoteVolume,
                        onToggleMute = onToggleRemoteMute,
                    )
                }
                val detailsSection: @Composable () -> Unit = {
                    if (scrollRemoteControls && !landscape) remoteDeviceRow()
                    if (!artBesideTitle && !detailsUnderCover) trackInfo()
                    scrubber()
                }
                val actionsSection: @Composable () -> Unit = {
                    curation()
                    if (scrollRemoteControls) volumeControls()
                }

                // Transport and utilities stay pinned. Volume joins them when space permits.
                val pinnedControls: @Composable () -> Unit = {
                    // Primary Transport Controls
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceEvenly,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        IconButton(onClick = onToggleShuffle, modifier = Modifier.size(sideButtonSize)) {
                            Icon(
                                imageVector = Icons.Filled.Shuffle,
                                contentDescription = stringResource(R.string.android_player_shuffle_cd),
                                tint = if (effectiveShuffle) colors.leafText else colors.textMuted,
                                modifier = Modifier.size(sideIconSize),
                            )
                        }
                        IconButton(onClick = onSkipPrevious, modifier = Modifier.size(skipButtonSize)) {
                            Icon(
                                imageVector = Icons.Filled.SkipPrevious,
                                contentDescription = stringResource(R.string.android_player_prev_cd),
                                tint = colors.textPrimary,
                                modifier = Modifier.size(skipIconSize),
                            )
                        }
                        val showPause = pb.isPlaying || (!isRemote && pb.playWhenReady && (pb.isBuffering || pb.isSeekPending))
                        val showBufferingRing = !isRemote && (pb.isBuffering || pb.isSeekPending)
                        Surface(
                            onClick = {
                                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                onTogglePlayPause()
                            },
                            color = if (activeTrackId == null && pb.queueTrackIds.isEmpty()) colors.surfaceHighest else colors.leafSolid,
                            shape = CircleShape,
                            modifier = Modifier.size(playButtonSize),
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                if (showBufferingRing) {
                                    CircularProgressIndicator(
                                        color = colors.leafInk.copy(alpha = 0.72f),
                                        trackColor = colors.leafInk.copy(alpha = 0.18f),
                                        strokeWidth = 2.5.dp,
                                        modifier = Modifier.size(playButtonSize - 8.dp),
                                    )
                                }
                                Icon(
                                    imageVector = if (showPause) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                                    contentDescription = stringResource(
                                        if (showPause) R.string.android_player_pause_cd else R.string.android_player_play_cd,
                                    ),
                                    tint = if (activeTrackId == null && pb.queueTrackIds.isEmpty()) colors.textSecondary else colors.leafInk,
                                    modifier = Modifier.size(playIconSize),
                                )
                            }
                        }
                        IconButton(onClick = onSkipNext, modifier = Modifier.size(skipButtonSize)) {
                            Icon(
                                imageVector = Icons.Filled.SkipNext,
                                contentDescription = stringResource(R.string.android_player_next_cd),
                                tint = colors.textPrimary,
                                modifier = Modifier.size(skipIconSize),
                            )
                        }
                        IconButton(onClick = onCycleRepeat, modifier = Modifier.size(sideButtonSize)) {
                            val icon = if (effectiveRepeat == Player.REPEAT_MODE_ONE) {
                                Icons.Filled.RepeatOne
                            } else {
                                Icons.Filled.Repeat
                            }
                            Icon(
                                imageVector = icon,
                                contentDescription = stringResource(R.string.android_player_repeat_cd),
                                tint = if (effectiveRepeat != Player.REPEAT_MODE_OFF) colors.leafText else colors.textMuted,
                                modifier = Modifier.size(sideIconSize),
                            )
                        }
                    }

                    if (isRemote && !scrollRemoteControls) volumeControls()

                    // Bottom Utility Strip: Connect Devices, Synced Lyrics, Up Next Queue
                    val queueCount = if (effectiveQueue.isNotEmpty()) {
                        effectiveQueue.size
                    } else {
                        pb.queueTrackIds.size
                    }
                    val showQueueCount = !(!isRemote && state.isLoadingQueue && queueCount == 0)
                    NowPlayingUtilityStrip(
                        // Keep the name pinned only when the device row scrolls away.
                        deviceLabel = if (scrollRemoteControls && !landscape) controlledDevice?.name else null,
                        isRemote = isRemote,
                        isConnectConnected = state.connectState?.connected == true,
                        showLyricsPanel = state.showLyricsPanel,
                        queueCount = queueCount,
                        showQueueCount = showQueueCount,
                        onOpenConnect = onOpenConnect,
                        onToggleLyrics = onToggleLyrics,
                        onOpenQueue = onOpenQueue,
                    )
                }

                if (landscape) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .weight(1f)
                            .padding(top = 6.dp),
                        horizontalArrangement = Arrangement.spacedBy(20.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(
                            modifier = Modifier.weight(0.45f).fillMaxHeight(),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            header()
                            remoteDeviceRow()
                            infoBanner(Modifier.heightIn(max = viewportHeight * 0.3f))
                            artSlot(Modifier.weight(1f).fillMaxWidth(), NOW_PLAYING_TWO_PANE_MAX_ARTWORK_DP)
                            if (detailsUnderCover) trackInfo()
                        }
                        Column(
                            modifier = Modifier
                                .weight(0.55f)
                                .fillMaxHeight(),
                            verticalArrangement = Arrangement.spacedBy(sectionGap, Alignment.CenterVertically),
                        ) {
                            Column(
                                modifier = Modifier
                                    .weight(1f, fill = false)
                                    .verticalScroll(rememberScrollState()),
                                verticalArrangement = Arrangement.spacedBy(sectionGap),
                            ) {
                                detailsSection()
                                actionsSection()
                            }
                            Column(verticalArrangement = Arrangement.spacedBy(sectionGap)) {
                                pinnedControls()
                            }
                        }
                    }
                } else {
                    // Reserve the explanation's measured height instead of painting it over the song.
                    infoBanner(Modifier.heightIn(max = viewportHeight * 0.3f))
                    BoxWithConstraints(
                        modifier = Modifier
                            .fillMaxWidth()
                            .weight(1f),
                    ) {
                        val previewInRow = artBesideTitle && pb.isPendingDiscovery
                        ArtworkOverDetailsLayout(
                            viewportHeight = maxHeight,
                            keepActionsTogether = previewInRow || (artBesideTitle && isRemote && activeTrackId != null),
                            minArtHeight = when {
                                state.showLyricsPanel -> 180.dp
                                pb.isPendingDiscovery && !showPreviewInfo -> 112.dp
                                else -> 80.dp
                            },
                            modifier = Modifier
                                .fillMaxWidth()
                                .verticalScroll(rememberScrollState()),
                            art = {
                                BoxWithConstraints(Modifier.fillMaxWidth()) {
                                    if (artBesideTitle) {
                                        // Keep the same cover size when the preview badge moves into the explanation.
                                        val maxEdge = when {
                                            maxWidth < 320.dp && !previewInRow -> 84.dp
                                            !previewInRow -> NOW_PLAYING_TWO_PANE_MAX_ARTWORK_DP.dp
                                            showPreviewInfo -> 78.dp
                                            else -> 112.dp
                                        }
                                        val edge = minOf(minHeight, maxWidth * 0.45f, maxEdge)
                                        Row(
                                            modifier = Modifier.fillMaxWidth().heightIn(min = minHeight),
                                            horizontalArrangement = Arrangement.spacedBy(16.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            artSlot(Modifier.size(edge), NOW_PLAYING_TWO_PANE_MAX_ARTWORK_DP)
                                            Column(Modifier.weight(1f)) { trackInfo() }
                                        }
                                    } else {
                                        artSlot(Modifier.fillMaxWidth().height(minHeight), NOW_PLAYING_MAX_ARTWORK_DP)
                                    }
                                }
                            },
                            details = {
                                Column(verticalArrangement = Arrangement.spacedBy(sectionGap)) { detailsSection() }
                            },
                            actions = {
                                Column(
                                    modifier = Modifier.padding(top = sectionGap),
                                    verticalArrangement = Arrangement.spacedBy(sectionGap),
                                ) { actionsSection() }
                            },
                        )
                    }
                    Column(
                        modifier = Modifier.padding(top = sectionGap),
                        verticalArrangement = Arrangement.spacedBy(sectionGap),
                    ) {
                        pinnedControls()
                    }
                }
            }

            // Always render 5-second Undo snackbar / status notice ABOVE NowPlayingSheet content
            if (state.pendingDrop != null) {
                UndoDropSnackbar(
                    pending = state.pendingDrop,
                    onUndo = onUndoPendingDrop,
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .padding(bottom = 16.dp),
                )
            } else if (state.notice != null) {
                SheetNoticeBanner(
                    notice = state.notice,
                    onDismiss = onDismissNotice,
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .padding(bottom = 4.dp),
                )
            }
        }
    }

    if (showSleepTimerSheet && !isRemote) {
        SleepTimerSheet(
            sleepTimer = sleepTimer,
            onDismiss = { showSleepTimerSheet = false },
            onSelectMinutes = onSelectSleepTimerMinutes,
            onSelectEndOfTrack = onSelectSleepTimerEndOfTrack,
            onExtendMinutes = onExtendSleepTimerMinutes,
            onCancelTimer = onCancelSleepTimer,
        )
    }

    if (state.showQueueSheet) {
        UpNextQueueSheet(
            state = state,
            artAuthority = artAuthority,
            onDismiss = onDismissQueue,
            onPlayIndex = { idx ->
                onPlayQueueIndex(idx)
                onDismissQueue()
            },
            onRemoveIndex = onRemoveQueueIndex,
            onMoveItem = onMoveQueueItem,
            onClearQueue = onClearQueue,
            onSetEndlessEnabled = onSetEndlessEnabled,
            onSetEndlessFeel = onSetEndlessFeel,
            onRefreshEndless = onRefreshEndless,
            onPromoteEndlessItem = onPromoteEndlessItem,
        )
    }
}

@Composable
internal fun NowPlayingUtilityStrip(
    deviceLabel: String?,
    isRemote: Boolean,
    isConnectConnected: Boolean,
    showLyricsPanel: Boolean,
    queueCount: Int,
    showQueueCount: Boolean,
    onOpenConnect: () -> Unit,
    onToggleLyrics: () -> Unit,
    onOpenQueue: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val fontScale = LocalDensity.current.fontScale
    val buttonLabelStyle = if (fontScale >= 1.12f) {
        type.bodySm.copy(fontSize = 11.sp, lineHeight = 14.sp)
    } else {
        type.bodySm
    }
    val countBadgeStyle = if (fontScale >= 1.12f) {
        type.monoXs.copy(fontSize = 9.5.sp, lineHeight = 12.sp)
    } else {
        type.monoXs
    }
    val devices = stringResource(R.string.android_player_devices)
    val lyrics = stringResource(R.string.android_player_lyrics)
    val queue = stringResource(R.string.android_player_queue)
    val count = if (showQueueCount) "($queueCount)" else null
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    // Measure the translated actions before giving the remaining space to the device.
    // A long device name can truncate, but a large font must never squeeze out a button.
    val requiredWidth = with(density) {
        fun buttonWidth(label: String, extra: Dp = 0.dp): Dp {
            val text = measurer.measure(label, buttonLabelStyle, softWrap = false).size.width.toDp()
            return maxOf(58.dp, 8.dp + 16.dp + 3.dp + text + extra)
        }
        val countWidth = if (count == null) 0.dp else {
            2.dp + measurer.measure(count, countBadgeStyle, softWrap = false).size.width.toDp()
        }
        buttonWidth(devices) + buttonWidth(lyrics) + buttonWidth(queue, countWidth)
    }
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val iconsOnly = requiredWidth > maxWidth
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            @Composable
            fun UtilityAction(
                icon: ImageVector,
                label: String,
                tint: Color,
                onClick: () -> Unit,
                modifier: Modifier = Modifier,
                labelColor: Color = colors.textSecondary,
                badge: String? = null,
            ) {
                if (iconsOnly) {
                    IconButton(onClick = onClick, modifier = Modifier.size(48.dp)) {
                        Icon(icon, if (badge == null) label else "$label $badge", tint = tint)
                    }
                } else {
                    TextButton(
                        onClick = onClick,
                        contentPadding = PaddingValues(horizontal = 4.dp, vertical = 4.dp),
                        modifier = modifier.heightIn(min = 44.dp),
                    ) {
                        Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(3.dp))
                        Text(
                            text = label,
                            style = buttonLabelStyle,
                            color = labelColor,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (badge != null) {
                            Spacer(Modifier.width(2.dp))
                            Text(
                                text = badge,
                                style = countBadgeStyle,
                                color = colors.textMuted,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
            }

            UtilityAction(
                icon = if (isRemote) Icons.Filled.CastConnected else Icons.Filled.Cast,
                label = deviceLabel ?: devices,
                tint = if (isRemote || isConnectConnected) colors.leafText else colors.textMuted,
                onClick = onOpenConnect,
                modifier = Modifier.weight(1f, fill = false),
                labelColor = if (isRemote) colors.leafText else colors.textSecondary,
            )
            UtilityAction(
                icon = Icons.Filled.Lyrics,
                label = lyrics,
                tint = if (showLyricsPanel) colors.leafText else colors.textMuted,
                onClick = onToggleLyrics,
                labelColor = if (showLyricsPanel) colors.leafText else colors.textSecondary,
            )
            UtilityAction(
                icon = Icons.AutoMirrored.Filled.QueueMusic,
                label = queue,
                tint = colors.textMuted,
                onClick = onOpenQueue,
                badge = count,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RemoteVolumeControlRow(
    volume: Float,
    muted: Boolean,
    onSetVolume: (Float) -> Unit,
    onToggleMute: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var isDragging by remember { mutableStateOf(false) }
    var dragValue by remember { mutableFloatStateOf(volume) }
    var lastDispatchMs by remember { mutableLongStateOf(0L) }

    val displayVolume = if (isDragging) {
        dragValue.coerceIn(0f, 1f)
    } else if (muted) {
        0f
    } else {
        volume.coerceIn(0f, 1f)
    }
    val volumeIcon = when {
        muted || displayVolume <= 0.01f -> Icons.AutoMirrored.Filled.VolumeOff
        displayVolume < 0.5f -> Icons.AutoMirrored.Filled.VolumeDown
        else -> Icons.AutoMirrored.Filled.VolumeUp
    }

    Surface(
        color = colors.surfaceLow.copy(alpha = 0.85f),
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth().testTag("RemoteVolumeRow"),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 4.dp, end = 12.dp, top = 2.dp, bottom = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            IconButton(
                onClick = onToggleMute,
                modifier = Modifier.size(40.dp),
            ) {
                Icon(
                    imageVector = volumeIcon,
                    contentDescription = stringResource(
                        if (muted) R.string.android_player_unmute_remote_cd else R.string.android_player_mute_remote_cd,
                    ),
                    tint = if (muted) colors.textMuted else colors.leafText,
                    modifier = Modifier.size(20.dp),
                )
            }
            Slider(
                value = displayVolume,
                onValueChange = { next ->
                    isDragging = true
                    dragValue = next
                    val now = System.currentTimeMillis()
                    if (now - lastDispatchMs >= 120L) {
                        lastDispatchMs = now
                        onSetVolume(next)
                    }
                },
                onValueChangeFinished = {
                    isDragging = false
                    onSetVolume(dragValue)
                },
                valueRange = 0f..1f,
                colors = SliderDefaults.colors(
                    thumbColor = colors.leafGlow,
                    activeTrackColor = colors.leafSolid,
                    inactiveTrackColor = colors.surfaceHighest,
                ),
                thumb = { SoulbeetSliderThumb(colors.leafGlow) },
                track = { sliderState ->
                    val span = (sliderState.valueRange.endInclusive - sliderState.valueRange.start)
                        .takeIf { it > 0f } ?: 1f
                    val frac = (sliderState.value - sliderState.valueRange.start) / span
                    SoulbeetSliderTrack(
                        fraction = frac,
                        activeColor = colors.leafSolid,
                        inactiveColor = colors.surfaceHighest,
                    )
                },
                modifier = Modifier
                    .weight(1f)
                    .height(36.dp),
            )
            Text(
                text = if (muted && !isDragging) {
                    stringResource(R.string.android_player_mute_upper)
                } else {
                    "${(displayVolume * 100f).roundToInt()}%"
                },
                style = type.monoXs,
                color = if (muted && !isDragging) colors.textMuted else colors.textSecondary,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@Composable
private fun NowPlayingScrubberSection(
    trackId: String?,
    deviceId: String?,
    playbackPositionMs: StateFlow<Long>,
    durationMs: Long,
    bufferedPositionMs: Long,
    isBuffering: Boolean,
    codecBadge: String,
    onToggleCodecInfo: () -> Unit,
    onSeekTo: (Long) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    PlaybackSeekBar(
        trackId = trackId,
        deviceId = deviceId,
        playbackPositionMs = playbackPositionMs,
        durationMs = durationMs,
        bufferedPositionMs = bufferedPositionMs,
        onSeekTo = onSeekTo,
    ) { displayPosMs ->
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = FormattingUtils.formatDurationMs(displayPosMs),
                style = type.monoSm,
                color = colors.textMuted,
                maxLines = 1,
                softWrap = false,
            )
            Box(
                modifier = Modifier.weight(1f),
                contentAlignment = Alignment.Center,
            ) {
                Surface(
                    onClick = onToggleCodecInfo,
                    // Give the seek row its full touch target without taking height from the cover.
                    modifier = Modifier.heightIn(max = 36.dp),
                    color = colors.surfaceHigh,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderDefault),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 3.dp),
                    ) {
                        if (isBuffering) {
                            CircularProgressIndicator(
                                color = colors.leafText,
                                trackColor = colors.surfaceHighest,
                                strokeWidth = 1.5.dp,
                                modifier = Modifier.size(10.dp),
                            )
                        }
                        Text(
                            text = codecBadge,
                            style = type.monoXs,
                            color = colors.leafText,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                    }
                }
            }
            Text(
                text = FormattingUtils.formatDurationMs(durationMs),
                style = type.monoSm,
                color = colors.textMuted,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@Composable
private fun SyncedLyricsPanel(
    state: AppUiState,
    playbackPositionMs: StateFlow<Long>,
    onSeekTo: (Long) -> Unit,
    onFetchLyrics: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val lyrics = state.lyricsData
    val listState = rememberLazyListState()
    val positionMs by playbackPositionMs.collectAsStateWithLifecycle()

    val activeIndex = remember(lyrics, positionMs) {
        if (lyrics != null && lyrics.synced) {
            LyricsSync.findActiveLyricIndex(lyrics.lines, positionMs, lyrics.offsetMs)
        } else {
            -1
        }
    }

    LaunchedEffect(activeIndex) {
        if (activeIndex >= 0) {
            listState.animateScrollToItem((activeIndex - 2).coerceAtLeast(0))
        }
    }

    Surface(
        modifier = modifier,
        color = colors.surfaceLow.copy(alpha = 0.85f),
        shape = SoulbeetShapes.lg,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        when {
            state.isFetchingLyrics -> {
                Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(color = colors.leafSolid)
                }
            }

            lyrics == null || lyrics.lines.isEmpty() -> BoxWithConstraints {
                val compact = maxHeight < 220.dp
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(if (compact) 6.dp else 24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    Text(
                        text = state.lyricsError ?: stringResource(
                            if (state.lyricsFetched) {
                                R.string.android_lyrics_not_found
                            } else {
                                R.string.android_lyrics_none_saved
                            },
                        ),
                        style = if (compact) type.bodySm.copy(fontSize = 12.sp, lineHeight = 15.sp) else type.body,
                        color = colors.textSecondary,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(if (compact) 4.dp else 12.dp))
                    OutlinedButton(
                        onClick = onFetchLyrics,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        modifier = Modifier.heightIn(min = 48.dp).testTag("LyricsAction"),
                    ) {
                        Text(
                            text = stringResource(
                                if (state.lyricsFetched) {
                                    R.string.android_common_try_again
                                } else {
                                    R.string.android_lyrics_fetch
                                },
                            ),
                            style = type.body,
                            color = colors.leafText,
                        )
                    }
                }
            }

            else -> {
                LazyColumn(
                    state = listState,
                    contentPadding = PaddingValues(horizontal = 20.dp, vertical = 24.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                    modifier = Modifier.fillMaxSize(),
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
                                .padding(vertical = 4.dp),
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun UpNextQueueSheet(
    state: AppUiState,
    artAuthority: String,
    onDismiss: () -> Unit,
    onPlayIndex: (Int) -> Unit,
    onRemoveIndex: (Int) -> Unit,
    onMoveItem: (fromIndex: Int, toIndex: Int) -> Unit,
    onClearQueue: () -> Unit,
    onSetEndlessEnabled: (Boolean) -> Unit,
    onSetEndlessFeel: (String) -> Unit,
    onRefreshEndless: () -> Unit,
    onPromoteEndlessItem: (Int) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val queueSheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = queueSheetState,
        sheetMaxWidth = Dp.Unspecified,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        PlayerSheetSystemBars()
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .displayCutoutPadding()
                .imePadding()
                .padding(horizontal = 16.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            val isRemote = state.isRemoteControlling
            val controlledDevice = state.controlledDevice
            val entries = state.effectiveQueueEntries
            val activeDisplayIndex = state.effectiveActiveDisplayIndex
            val isShuffled = state.effectiveShuffleEnabled && entries.isNotEmpty()
            val shuffleSuffix = if (isShuffled) " · ${stringResource(R.string.android_queue_shuffled_upper)}" else ""
            val tracksCountUpper = pluralStringResource(R.plurals.android_plural_tracks_upper, entries.size, entries.size)
            val isQueueLoading = !isRemote && state.isLoadingQueue && entries.isEmpty()
            val endlessEnabled = state.effectiveEndlessEnabled
            val endlessFeel = state.playback.endlessFeel
            val endlessLoading = !isRemote && state.playback.endlessLoading
            val repeatMode = state.effectiveRepeatMode
            val (endlessEntries, manualEntries) = remember(entries, activeDisplayIndex) {
                entries.partition { it.displayIndex > activeDisplayIndex && it.isEndless }
            }
            val lastManualDisplayIndex = remember(manualEntries, entries) {
                manualEntries.lastOrNull()?.displayIndex ?: entries.lastIndex
            }
            val listState = rememberLazyListState(
                initialFirstVisibleItemIndex = activeDisplayIndex.coerceAtLeast(0),
            )

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_queue_up_next),
                        style = type.titleMd,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = when {
                            isQueueLoading -> stringResource(R.string.android_queue_loading_upper)
                            controlledDevice != null ->
                                "${controlledDevice.name.uppercase()} · $tracksCountUpper$shuffleSuffix"
                            else -> "$tracksCountUpper$shuffleSuffix"
                        },
                        style = type.monoXs,
                        color = if (controlledDevice != null || isShuffled) colors.leafText else colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (!isRemote && entries.isNotEmpty()) {
                    TextButton(
                        onClick = onClearQueue,
                        modifier = Modifier.heightIn(min = 48.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_queue_clear),
                            style = type.monoSm,
                            color = colors.crimsonText,
                        )
                    }
                }
            }

            when {
                isQueueLoading -> {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 24.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(10.dp))
                        Text(
                            text = stringResource(R.string.android_queue_loading),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                entries.isEmpty() -> {
                    Text(
                        text = stringResource(R.string.android_queue_empty),
                        style = type.bodySm,
                        color = colors.textSecondary,
                        modifier = Modifier.padding(vertical = 24.dp),
                    )
                }

                else -> {
                    LazyColumn(
                        state = listState,
                        modifier = Modifier
                            .fillMaxWidth()
                            .weight(1f, fill = false)
                            .heightIn(max = 580.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        items(
                            items = manualEntries,
                            key = { entry -> "q_${entry.index}_${entry.track.id}" },
                        ) { entry ->
                            val idx = entry.index
                            val displayIdx = entry.displayIndex
                            val track = entry.track
                            val isPlaying = displayIdx == activeDisplayIndex
                            val canMoveUp = if (displayIdx > activeDisplayIndex) {
                                displayIdx > activeDisplayIndex + 1
                            } else {
                                displayIdx > 0
                            }
                            val canMoveDown = if (displayIdx < activeDisplayIndex) {
                                displayIdx < activeDisplayIndex - 1
                            } else {
                                displayIdx < lastManualDisplayIndex
                            }
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 60.dp)
                                    .clip(SoulbeetShapes.sm)
                                    .background(if (isPlaying) colors.surfaceLow else Color.Transparent)
                                    .clickable { onPlayIndex(idx) }
                                    .padding(horizontal = 4.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                TrackArtwork(
                                    coverArtId = track.coverArtId,
                                    artAuthority = artAuthority,
                                    fallbackTitle = track.title,
                                    size = 38.dp,
                                    shape = SoulbeetShapes.xs,
                                )
                                Column(
                                    modifier = Modifier.weight(1f),
                                    verticalArrangement = Arrangement.spacedBy(2.dp),
                                ) {
                                    Text(
                                        text = track.title,
                                        style = type.body,
                                        color = if (isPlaying) colors.leafText else colors.textPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = track.artistName,
                                        style = type.bodySm,
                                        color = colors.textSecondary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    if (!isRemote && !isPlaying) {
                                        IconButton(
                                            onClick = { onMoveItem(displayIdx, displayIdx - 1) },
                                            enabled = canMoveUp,
                                            modifier = Modifier.size(40.dp),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Filled.KeyboardArrowUp,
                                                contentDescription = stringResource(R.string.android_queue_move_up_cd),
                                                tint = if (canMoveUp) colors.textSecondary else colors.textDisabled,
                                                modifier = Modifier.size(18.dp),
                                            )
                                        }
                                        Spacer(modifier = Modifier.width(2.dp))
                                        IconButton(
                                            onClick = { onMoveItem(displayIdx, displayIdx + 1) },
                                            enabled = canMoveDown,
                                            modifier = Modifier.size(40.dp),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Filled.KeyboardArrowDown,
                                                contentDescription = stringResource(R.string.android_queue_move_down_cd),
                                                tint = if (canMoveDown) colors.textSecondary else colors.textDisabled,
                                                modifier = Modifier.size(18.dp),
                                            )
                                        }
                                        Spacer(modifier = Modifier.width(6.dp))
                                    }
                                    IconButton(
                                        onClick = { onRemoveIndex(idx) },
                                        modifier = Modifier.size(40.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Filled.Close,
                                            contentDescription = stringResource(R.string.android_queue_remove_cd),
                                            tint = colors.textMuted,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                }
                            }
                        }

                        // Endless Section Divider (works in both local and remote Connect mode)
                        item(key = "endless_section_divider") {
                            EndlessQueueSectionHeader(
                                enabled = endlessEnabled,
                                feel = endlessFeel,
                                endlessCount = endlessEntries.size,
                                isRemote = isRemote,
                                isPausedByRepeat = endlessEnabled && repeatMode != Player.REPEAT_MODE_OFF,
                                isLoading = endlessLoading,
                                onToggleEnabled = onSetEndlessEnabled,
                                onSelectFeel = onSetEndlessFeel,
                                onRefresh = onRefreshEndless,
                            )
                        }

                        if (endlessEnabled || endlessEntries.isNotEmpty()) {
                            items(
                                items = endlessEntries,
                                key = { entry -> "endless_${entry.index}_${entry.track.id}" },
                            ) { entry ->
                                EndlessQueueTrackRow(
                                    entry = entry,
                                    artAuthority = artAuthority,
                                    isOfflineCached = !isRemote && state.offlineTrackIds.contains(entry.track.id),
                                    onPlay = { onPlayIndex(entry.index) },
                                    onPromote = if (isRemote) null else ({ onPromoteEndlessItem(entry.index) }),
                                    onRemove = { onRemoveIndex(entry.index) },
                                )
                            }

                            if (endlessEnabled && endlessLoading) {
                                item(key = "endless_loading_row") {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 12.dp, vertical = 12.dp),
                                        horizontalArrangement = Arrangement.Center,
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        CircularProgressIndicator(
                                            color = colors.leafSolid,
                                            strokeWidth = 2.dp,
                                            modifier = Modifier.size(16.dp),
                                        )
                                        Spacer(modifier = Modifier.width(8.dp))
                                        Text(
                                            text = stringResource(R.string.android_endless_loading),
                                            style = type.bodySm,
                                            color = colors.textSecondary,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun EndlessQueueSectionHeader(
    enabled: Boolean,
    feel: String,
    endlessCount: Int,
    isRemote: Boolean,
    isPausedByRepeat: Boolean,
    isLoading: Boolean,
    onToggleEnabled: (Boolean) -> Unit,
    onSelectFeel: (String) -> Unit,
    onRefresh: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 8.dp, bottom = 4.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        HorizontalDivider(color = colors.borderSubtle)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.weight(1f),
            ) {
                Icon(
                    imageVector = Icons.Filled.AllInclusive,
                    contentDescription = null,
                    tint = if (enabled) colors.leafText else colors.textMuted,
                    modifier = Modifier.size(18.dp),
                )
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = if (endlessCount > 0) {
                            stringResource(R.string.android_endless_title_count, endlessCount)
                        } else {
                            stringResource(R.string.android_endless_title)
                        },
                        style = type.titleMd,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (isPausedByRepeat) {
                        Text(
                            text = stringResource(R.string.android_endless_paused_repeat),
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    } else if (!enabled) {
                        Text(
                            text = stringResource(R.string.android_endless_description),
                            style = type.bodySm,
                            color = colors.textMuted,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (enabled && !isRemote) {
                    IconButton(
                        onClick = onRefresh,
                        enabled = !isLoading,
                        modifier = Modifier.size(40.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Refresh,
                            contentDescription = stringResource(R.string.android_endless_refresh_cd),
                            tint = if (isLoading) colors.textDisabled else colors.textSecondary,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
                Switch(
                    checked = enabled,
                    onCheckedChange = onToggleEnabled,
                    colors = SwitchDefaults.colors(
                        checkedThumbColor = colors.leafInk,
                        checkedTrackColor = colors.leafSolid,
                        uncheckedThumbColor = colors.textMuted,
                        uncheckedTrackColor = colors.surface,
                    ),
                )
            }
        }

        if (enabled && !isRemote) {
            EndlessFeelSelector(
                feel = feel,
                onSelectFeel = onSelectFeel,
                modifier = Modifier.padding(horizontal = 4.dp),
            )
        }
    }
}

@Composable
internal fun EndlessFeelSelector(
    feel: String,
    onSelectFeel: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val fontScale = LocalDensity.current.fontScale
    val feelLabelStyle = if (fontScale >= 1.12f) {
        type.bodySm.copy(fontSize = 11.sp, lineHeight = 14.sp)
    } else {
        type.bodySm
    }
    val feelOptions = listOf(
        ENDLESS_FEEL_TIGHT to stringResource(R.string.android_endless_feel_tight),
        ENDLESS_FEEL_BALANCED to stringResource(R.string.android_endless_feel_balanced),
        ENDLESS_FEEL_ADVENTUROUS to stringResource(R.string.android_endless_feel_adventurous),
    )
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(3.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            feelOptions.forEach { (key, label) ->
                val selected = feel == key
                Surface(
                    onClick = { if (!selected) onSelectFeel(key) },
                    color = if (selected) colors.leafSurface else Color.Transparent,
                    shape = SoulbeetShapes.xs,
                    border = if (selected) {
                        BorderStroke(1.dp, colors.leafText.copy(alpha = 0.55f))
                    } else {
                        null
                    },
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 44.dp),
                ) {
                    Box(
                        contentAlignment = Alignment.Center,
                        modifier = Modifier.padding(horizontal = 4.dp, vertical = 6.dp),
                    ) {
                        Text(
                            text = label,
                            style = feelLabelStyle,
                            color = if (selected) colors.leafText else colors.textSecondary,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                            textAlign = TextAlign.Center,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun EndlessQueueTrackRow(
    entry: QueueTrack,
    artAuthority: String,
    isOfflineCached: Boolean = false,
    onPlay: () -> Unit,
    onPromote: (() -> Unit)?,
    onRemove: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val track = entry.track
    val reasonLabel = entry.reasonLabel?.trim()?.takeIf { it.isNotEmpty() }
    val hasLine3 = reasonLabel != null || track.isDiscovery || isOfflineCached
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 60.dp)
            .clip(SoulbeetShapes.sm)
            .clickable(onClick = onPlay)
            .padding(horizontal = 4.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        TrackArtwork(
            coverArtId = track.coverArtId,
            artAuthority = artAuthority,
            fallbackTitle = track.title,
            size = 38.dp,
            shape = SoulbeetShapes.xs,
        )
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = track.title,
                style = type.body,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = track.artistName,
                style = type.bodySm,
                color = colors.textSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (hasLine3) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.padding(top = 2.dp),
                ) {
                    if (reasonLabel != null) {
                        Surface(
                            color = colors.surfaceHighest,
                            shape = SoulbeetShapes.xs,
                            modifier = Modifier.weight(1f, fill = false),
                        ) {
                            Text(
                                text = reasonLabel,
                                style = type.monoXs,
                                color = colors.textSecondary,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                            )
                        }
                    }
                    if (track.isDiscovery) {
                        Surface(
                            color = colors.accentSurface,
                            shape = SoulbeetShapes.xs,
                        ) {
                            Text(
                                text = stringResource(R.string.android_endless_disc_badge),
                                style = type.monoXs,
                                color = colors.accentText,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 2.dp),
                            )
                        }
                    }
                    if (isOfflineCached) {
                        Surface(
                            color = colors.leafSurface,
                            shape = SoulbeetShapes.xs,
                        ) {
                            Text(
                                text = stringResource(R.string.android_player_cached_upper),
                                style = type.monoXs,
                                color = colors.leafText,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 2.dp),
                            )
                        }
                    }
                }
            }
        }
        Row(
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (onPromote != null) {
                IconButton(
                    onClick = onPromote,
                    modifier = Modifier.size(48.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.ArrowUpward,
                        contentDescription = stringResource(R.string.android_endless_promote_cd, track.title),
                        tint = colors.leafText,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
            IconButton(
                onClick = onRemove,
                modifier = Modifier.size(48.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Close,
                    contentDescription = stringResource(R.string.android_queue_remove_item_cd, track.title),
                    tint = colors.textMuted,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectDevicesSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onReconnect: () -> Unit,
    onControlRemote: (String) -> Unit,
    onUseLocal: () -> Unit,
    onClaimActive: () -> Unit,
    onTransferTo: (String) -> Unit,
    onRenameDevice: (String) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val connect = state.connectState
    val isConnecting = !state.config.offlineOnly &&
        state.isConnectingConnectWs &&
        connect?.connected != true
    val isConnected = !state.config.offlineOnly && connect?.connected == true
    val selfId = state.config.deviceId
    val controlledDevice = state.controlledDevice
    val hasLocalQueue = state.playback.currentTrackId != null || state.playback.queueTrackIds.isNotEmpty()
    val hasRemoteQueue = state.isRemoteControlling && state.controlledSnapshot?.hasTransferableContent() == true
    val canTransfer = hasLocalQueue || hasRemoteQueue
    val hasOtherActive = connect?.activeDeviceId != null && connect.activeDeviceId != selfId

    var editingSelfName by remember { mutableStateOf(false) }
    var draftDeviceName by remember(state.config.deviceName) { mutableStateOf(state.config.deviceName) }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        PlayerSheetSystemBars()
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .displayCutoutPadding()
                .imePadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    stringResource(R.string.android_connect_title),
                    style = type.titleMd,
                    color = colors.textPrimary,
                )
                Surface(
                    color = if (isConnected) colors.leafSurface else colors.surface,
                    shape = SoulbeetShapes.full,
                ) {
                    Text(
                        text = stringResource(
                            when {
                                isConnected -> R.string.android_connect_status_connected
                                isConnecting -> R.string.android_connect_status_connecting
                                else -> R.string.android_connect_status_disconnected
                            },
                        ),
                        style = type.monoXs,
                        color = when {
                            isConnected -> colors.leafText
                            isConnecting -> colors.textSecondary
                            else -> colors.textMuted
                        },
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                    )
                }
            }

            if (controlledDevice != null) {
                Surface(
                    color = colors.leafSurface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.45f)),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Icon(
                                imageVector = devicePlatformIcon(controlledDevice.platform),
                                contentDescription = null,
                                tint = colors.leafText,
                                modifier = Modifier.size(18.dp),
                            )
                            Text(
                                text = stringResource(R.string.android_player_controlling, controlledDevice.name),
                                style = type.bodySm,
                                color = colors.leafText,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Surface(
                                onClick = onClaimActive,
                                color = colors.leafSolid,
                                shape = SoulbeetShapes.full,
                            ) {
                                Text(
                                    text = stringResource(R.string.android_connect_play_phone),
                                    style = type.monoXs,
                                    color = colors.leafInk,
                                    maxLines = 1,
                                    softWrap = false,
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                                )
                            }
                            Surface(
                                onClick = onUseLocal,
                                color = colors.surface,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.borderDefault),
                            ) {
                                Text(
                                    text = stringResource(R.string.android_connect_use_local),
                                    style = type.monoXs,
                                    color = colors.textPrimary,
                                    maxLines = 1,
                                    softWrap = false,
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                                )
                            }
                        }
                    }
                }
            }

            val devices = remember(connect?.devices, selfId) {
                connect?.devices.orEmpty().sortedWith(
                    compareByDescending<org.soulbeet.core.FfiConnectDevice> { it.deviceId == selfId }
                        .thenByDescending { it.isActive }
                        .thenBy { it.name.lowercase() },
                )
            }

            when {
                isConnecting -> {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(18.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_connect_connecting_msg),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                !isConnected -> {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(
                            text = stringResource(
                                if (state.config.offlineOnly) {
                                    R.string.android_connect_offline_msg
                                } else {
                                    R.string.android_connect_disconnected_msg
                                },
                            ),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                        if (!state.config.offlineOnly) {
                            OutlinedButton(
                                onClick = onReconnect,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.45f)),
                                modifier = Modifier.heightIn(min = 48.dp),
                            ) {
                                Text(
                                    text = stringResource(R.string.android_transfers_reconnect),
                                    style = type.bodySm,
                                    color = colors.leafText,
                                )
                            }
                        }
                    }
                }

                devices.isEmpty() -> {
                    Text(
                        text = stringResource(R.string.android_connect_only_device_msg),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }

                else -> {
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 380.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        items(devices, key = { it.deviceId }) { dev ->
                            val isSelf = dev.deviceId == selfId
                            val isControlled = state.controlledDeviceId == dev.deviceId
                            val devSnap = connect?.snapshots?.get(dev.deviceId) ?: dev.snapshot
                            val trackTitle = if (isSelf && state.playback.title.isNotBlank()) {
                                state.playback.title
                            } else {
                                devSnap?.title.orEmpty()
                            }
                            val trackArtist = if (isSelf && state.playback.title.isNotBlank()) {
                                state.playback.artist
                            } else {
                                devSnap?.artist.orEmpty()
                            }
                            val trackIsPlaying = if (isSelf && state.playback.currentTrackId != null) {
                                state.playback.isPlaying
                            } else {
                                devSnap?.isPlaying ?: false
                            }
                            val highlight = isControlled || dev.isActive

                            Surface(
                                onClick = {
                                    if (isSelf) {
                                        onUseLocal()
                                    } else {
                                        onControlRemote(dev.deviceId)
                                    }
                                },
                                color = if (highlight) colors.leafSurface else colors.surface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(
                                    1.dp,
                                    if (highlight) colors.leafText.copy(alpha = 0.45f) else colors.borderSubtle,
                                ),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 64.dp),
                            ) {
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = 14.dp, vertical = 12.dp),
                                    verticalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    ) {
                                        val platformLabel = localizedDevicePlatformLabel(dev.platform)
                                        Icon(
                                            imageVector = devicePlatformIcon(dev.platform),
                                            contentDescription = platformLabel,
                                            tint = if (highlight) colors.leafText else colors.textMuted,
                                            modifier = Modifier.size(22.dp),
                                        )
                                        Column(
                                            modifier = Modifier.weight(1f),
                                            verticalArrangement = Arrangement.spacedBy(2.dp),
                                        ) {
                                            Row(
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                            ) {
                                                Text(
                                                    text = dev.name,
                                                    style = type.body,
                                                    color = colors.textPrimary,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.weight(1f, fill = false),
                                                )
                                                if (isSelf) {
                                                    Text(
                                                        text = stringResource(R.string.android_connect_this_device),
                                                        style = type.monoXs,
                                                        color = colors.textMuted,
                                                        maxLines = 1,
                                                        softWrap = false,
                                                    )
                                                }
                                            }
                                            if (trackTitle.isNotBlank()) {
                                                val stateLabel = stringResource(
                                                    if (trackIsPlaying) {
                                                        R.string.android_connect_state_playing
                                                    } else {
                                                        R.string.android_connect_state_paused
                                                    },
                                                )
                                                val summary = if (trackArtist.isNotBlank()) {
                                                    "$stateLabel · $trackTitle · $trackArtist"
                                                } else {
                                                    "$stateLabel · $trackTitle"
                                                }
                                                Text(
                                                    text = summary,
                                                    style = type.bodySm,
                                                    color = if (trackIsPlaying) colors.leafText else colors.textSecondary,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            } else {
                                                val activityLabel = stringResource(
                                                    if (dev.isActive) {
                                                        R.string.android_connect_state_active
                                                    } else {
                                                        R.string.android_connect_state_idle
                                                    },
                                                )
                                                Text(
                                                    text = "$platformLabel · $activityLabel",
                                                    style = type.monoXs,
                                                    color = colors.textMuted,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                        }
                                        if (isSelf && !editingSelfName) {
                                            IconButton(
                                                onClick = {
                                                    draftDeviceName = dev.name
                                                    editingSelfName = true
                                                },
                                                modifier = Modifier.size(44.dp),
                                            ) {
                                                Icon(
                                                    imageVector = Icons.Filled.Edit,
                                                    contentDescription = stringResource(R.string.android_connect_rename_cd),
                                                    tint = colors.textSecondary,
                                                    modifier = Modifier.size(18.dp),
                                                )
                                            }
                                        }
                                    }

                                    // Inline rename editor for (This device)
                                    if (isSelf && editingSelfName) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            OutlinedTextField(
                                                value = draftDeviceName,
                                                onValueChange = { draftDeviceName = it.take(128) },
                                                singleLine = true,
                                                placeholder = {
                                                    Text(
                                                        stringResource(R.string.android_connect_device_name_placeholder),
                                                        style = type.bodySm,
                                                    )
                                                },
                                                textStyle = type.bodySm.copy(color = colors.textPrimary),
                                                colors = OutlinedTextFieldDefaults.colors(
                                                    focusedBorderColor = colors.leafSolid,
                                                    unfocusedBorderColor = colors.borderDefault,
                                                    cursorColor = colors.leafGlow,
                                                ),
                                                modifier = Modifier.weight(1f),
                                            )
                                            IconButton(
                                                onClick = {
                                                    val clean = draftDeviceName.trim()
                                                    if (clean.isNotEmpty()) {
                                                        onRenameDevice(clean)
                                                        editingSelfName = false
                                                    }
                                                },
                                                modifier = Modifier.size(44.dp),
                                            ) {
                                                Icon(
                                                    imageVector = Icons.Filled.Check,
                                                    contentDescription = stringResource(R.string.android_connect_save_name_cd),
                                                    tint = colors.leafText,
                                                )
                                            }
                                            IconButton(
                                                onClick = { editingSelfName = false },
                                                modifier = Modifier.size(44.dp),
                                            ) {
                                                Icon(
                                                    imageVector = Icons.Filled.Close,
                                                    contentDescription = stringResource(R.string.android_connect_cancel_rename_cd),
                                                    tint = colors.textMuted,
                                                )
                                            }
                                        }
                                    }

                                    // Explicit action pills per device
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        if (isSelf) {
                                            if (state.isRemoteControlling || hasOtherActive) {
                                                Surface(
                                                    onClick = onClaimActive,
                                                    color = colors.leafSolid,
                                                    shape = SoulbeetShapes.full,
                                                ) {
                                                    Text(
                                                        text = stringResource(R.string.android_player_play_here),
                                                        style = type.monoXs,
                                                        color = colors.leafInk,
                                                        maxLines = 1,
                                                        softWrap = false,
                                                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                                    )
                                                }
                                                if (state.isRemoteControlling) {
                                                    Surface(
                                                        onClick = onUseLocal,
                                                        color = colors.surfaceHigh,
                                                        shape = SoulbeetShapes.full,
                                                        border = BorderStroke(1.dp, colors.borderDefault),
                                                    ) {
                                                        Text(
                                                            text = stringResource(R.string.android_player_local),
                                                            style = type.monoXs,
                                                            color = colors.textPrimary,
                                                            maxLines = 1,
                                                            softWrap = false,
                                                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                                        )
                                                    }
                                                }
                                            } else {
                                                Surface(
                                                    color = colors.leafSurface,
                                                    shape = SoulbeetShapes.full,
                                                    border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.45f)),
                                                ) {
                                                    Text(
                                                        text = stringResource(
                                                            if (dev.isActive) {
                                                                R.string.android_connect_badge_active
                                                            } else {
                                                                R.string.android_connect_badge_this_phone
                                                            },
                                                        ),
                                                        style = type.monoXs,
                                                        color = colors.leafText,
                                                        maxLines = 1,
                                                        softWrap = false,
                                                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                                    )
                                                }
                                            }
                                        } else {
                                            Surface(
                                                onClick = { onControlRemote(dev.deviceId) },
                                                color = if (isControlled) colors.leafSolid else colors.surfaceHigh,
                                                shape = SoulbeetShapes.full,
                                                border = if (isControlled) {
                                                    null
                                                } else {
                                                    BorderStroke(1.dp, colors.leafText.copy(alpha = 0.4f))
                                                },
                                            ) {
                                                Text(
                                                    text = stringResource(
                                                        if (isControlled) {
                                                            R.string.android_connect_badge_controlling
                                                        } else {
                                                            R.string.android_connect_action_control
                                                        },
                                                    ),
                                                    style = type.monoXs,
                                                    color = if (isControlled) colors.leafInk else colors.leafText,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                                )
                                            }
                                            if (!isControlled && canTransfer) {
                                                Surface(
                                                    onClick = { onTransferTo(dev.deviceId) },
                                                    color = colors.accentSurface,
                                                    shape = SoulbeetShapes.full,
                                                    border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f)),
                                                ) {
                                                    Row(
                                                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                                        verticalAlignment = Alignment.CenterVertically,
                                                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                                                    ) {
                                                        Icon(
                                                            imageVector = Icons.Filled.SwapHoriz,
                                                            contentDescription = null,
                                                            tint = colors.accentText,
                                                            modifier = Modifier.size(13.dp),
                                                        )
                                                        Text(
                                                            text = stringResource(R.string.android_connect_action_transfer),
                                                            style = type.monoXs,
                                                            color = colors.accentText,
                                                            maxLines = 1,
                                                            softWrap = false,
                                                        )
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            IconButton(
                onClick = onDismiss,
                modifier = Modifier.align(Alignment.End).size(48.dp),
            ) {
                Icon(
                    Icons.Filled.Close,
                    contentDescription = stringResource(R.string.android_common_close),
                    tint = colors.textMuted,
                )
            }
        }
    }
}
