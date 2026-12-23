package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.material.icons.automirrored.rounded.PlaylistAdd
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.Cast
import androidx.compose.material.icons.filled.CastConnected
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Lyrics
import androidx.compose.material.icons.filled.Repeat
import androidx.compose.material.icons.filled.RepeatOne
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material.icons.filled.SwapHoriz
import androidx.compose.material.icons.outlined.Bedtime
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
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
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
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
import org.soulbeet.app.R
import org.soulbeet.app.hasTransferableContent
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.LyricsSync
import org.soulbeet.app.isDecisionOff
import org.soulbeet.app.playingSong
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.DecisionIcons
import org.soulbeet.app.ui.components.DecisionSize
import org.soulbeet.app.ui.components.DiscoveryCurationRow
import org.soulbeet.app.ui.components.DotsMenu
import org.soulbeet.app.ui.components.EqualWidthActions
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.PlayControlIcon
import org.soulbeet.app.ui.components.PlaybackDeviceLabel
import org.soulbeet.app.ui.components.PlaybackNoticeLine
import org.soulbeet.app.ui.components.PlaybackSeekBar
import org.soulbeet.app.ui.components.SWITCHED_OFF_ALPHA
import org.soulbeet.app.ui.components.devicePlatformIcon
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.SoulbeetSliderThumb
import org.soulbeet.app.ui.components.SoulbeetSliderTrack
import org.soulbeet.app.ui.components.StarStrip
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.components.overContent
import org.soulbeet.app.ui.components.playControl
import org.soulbeet.app.ui.previewHintResource
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.FailureAction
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

/** The cover shrinks to this before a row of buttons leaves the screen. */
private val SmallCover = 48.dp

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
    hasLineBelow: Boolean,
    maxSizeDp: Float = NOW_PLAYING_MAX_ARTWORK_DP,
): Float {
    val lineDp = if (hasLineBelow) 34f else 0f
    val verticalPaddingDp = 12f
    val usableHeight = (availableHeightDp - lineDp - verticalPaddingDp).coerceAtLeast(0f)
    return minOf(availableWidthDp.coerceAtLeast(0f), usableHeight, maxSizeDp)
}

/**
 * Stacks [art], [details], [actions] and [below]. Measure the controls first and use spare height
 * for artwork. On short screens keep each group together at the initial scroll position, [actions]
 * before [below].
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
    below: @Composable () -> Unit,
    modifier: Modifier = Modifier,
) {
    Layout(
        content = {
            Box(propagateMinConstraints = true) { art() }
            Box(propagateMinConstraints = true) { details() }
            Box(propagateMinConstraints = true) { actions() }
            Box(propagateMinConstraints = true) { below() }
        },
        modifier = modifier,
    ) { measurables, constraints ->
        val width = constraints.maxWidth
        val fullWidth = Constraints(minWidth = width, maxWidth = width)
        val detailsPlaceable = measurables[1].measure(fullWidth)
        val actionRow = measurables[2].measure(fullWidth)
        val belowRow = measurables[3].measure(fullWidth)
        val controls = actionRow.height + belowRow.height
        val viewport = viewportHeight.roundToPx()
        val minimum = minArtHeight.roundToPx()
        val aboveActions = viewport - detailsPlaceable.height
        val artHeight = when {
            !keepActionsTogether -> (aboveActions - controls).coerceAtLeast(minimum)
            aboveActions - controls >= minimum -> aboveActions - controls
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
        val controlsHeight = detailsPlaceable.height + controls
        val extra = if (keepActionsTogether && actionTop + actionRow.height > viewport) {
            (viewport - controlsHeight).coerceAtLeast(0)
        } else 0
        layout(width, actionTop + controls + extra) {
            artPlaceable.place(0, 0)
            detailsPlaceable.place(0, artPlaceable.height)
            actionRow.place(0, actionTop + extra / 2)
            belowRow.place(0, actionTop + extra / 2 + actionRow.height)
        }
    }
}

/** "Discovery · 9d left", as far as the time is known. */
@Composable
private fun discoveryLine(daysLeft: Long?): String = when (daysLeft) {
    null -> stringResource(R.string.player_discovery_badge)
    0L -> stringResource(R.string.player_discovery_badge_urgent, stringResource(R.string.player_expires_today))
    else -> stringResource(R.string.player_discovery_badge_urgent, stringResource(R.string.player_days_left_short, daysLeft.toInt()))
}

/** As wide as there is room and [out] more on both sides. */
private fun Modifier.reachingOut(out: Dp): Modifier = layout { measurable, constraints ->
    val extra = out.roundToPx()
    val width = constraints.maxWidth + 2 * extra
    val placeable = measurable.measure(constraints.copy(minWidth = width, maxWidth = width))
    layout(constraints.maxWidth, placeable.height) { placeable.place(-extra, 0) }
}

/** Leaves the rest of the line to what follows. */
private fun Modifier.widthInShare(share: Float): Modifier = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints.copy(minWidth = 0, maxWidth = (constraints.maxWidth * share).toInt()))
    layout(placeable.width, placeable.height) { placeable.place(0, 0) }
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
    onRecover: (FailureAction) -> Unit,
    onSkipNext: () -> Unit,
    onSkipPrevious: () -> Unit,
    onSeekTo: (Long) -> Unit,
    onToggleShuffle: () -> Unit,
    onCycleRepeat: () -> Unit,
    onRate: (Int) -> Unit,
    onAddToPlaylist: () -> Unit,
    onShareTrack: () -> Unit,
    onClickPlayingFrom: () -> Unit,
    onClickTitleOrAlbum: () -> Unit,
    onClickArtist: () -> Unit,
    onToggleLyrics: () -> Unit,
    onFetchLyrics: () -> Unit,
    onOpenQueue: () -> Unit,
    onDismissQueue: () -> Unit,
    queueActions: QueueActions,
    onOpenConnect: () -> Unit,
    onClaimActiveDevice: () -> Unit,
    onSetRemoteVolume: (Float) -> Unit,
    onToggleRemoteMute: () -> Unit,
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
    val previewHint = stringResource(pb.previewHintResource())
    val controlledDevice = state.controlledDevice
    val away = state.awayDevice != null
    val isRemote = state.isRemoteControlling
    val effectiveShuffle = state.effectiveShuffleEnabled
    val effectiveRepeat = state.effectiveRepeatMode
    val effectiveQueue = state.effectiveQueueTracks
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    var showCodecInfo by remember(pb.currentTrackId) { mutableStateOf(false) }
    var showPreviewInfo by remember(pb.currentTrackId) { mutableStateOf(false) }
    val togglePreviewInfo = {
        showPreviewInfo = !showPreviewInfo
        if (showPreviewInfo) {
            showCodecInfo = false
            if (state.notice != null) onDismissNotice()
        }
    }
    var showSleepTimerSheet by rememberSaveable { mutableStateOf(false) }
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
    // Both lines stay until the song changes, so that nothing moves when it is kept.
    var reasonLine by remember(activeTrackId) { mutableStateOf<String?>(null) }
    remember(discoveryInfo) { FormattingUtils.parseDiscoveryReason(discoveryInfo?.reasonJson) }
        ?.takeIf { it.isNotBlank() && it != reasonLine }
        ?.let { reasonLine = it }
    var hasDiscoveryLine by remember(activeTrackId) { mutableStateOf(pb.isPendingDiscovery) }
    if (pb.isPendingDiscovery && !hasDiscoveryLine) hasDiscoveryLine = true
    val discoveryLine = discoveryLine(FormattingUtils.discoveryDaysLeft(discoveryInfo?.expiresAt))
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
        FloatingNotice(state.notice, onDismissNotice)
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
                viewportHeight < 420.dp -> 4.dp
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
            val sideButtonSize = if (bigTransport) 56.dp else 48.dp
            val sideIconSize = if (bigTransport) 30.dp else 22.dp
            val starButtonSize = if (isCompact) 38.dp else 42.dp

            val landscape = layoutMode == NowPlayingLayoutMode.SideBySide
            // Leave room to scroll past the seek bar, even when controlling a remote device.
            val scrollRemoteControls = isRemote && (landscape || viewportHeight < 420.dp)
            // The device and volume rows take about 100 dp on remote players.
            // Reserve enough height for the cover, track details and both rows of actions.
            val compactHeight = if (isRemote && !scrollRemoteControls) 640.dp else 540.dp
            val artBesideTitle = !state.showLyricsPanel && !landscape &&
                (layoutMode == NowPlayingLayoutMode.Square || viewportHeight < compactHeight)

            val textBesideCover = with(LocalDensity.current) {
                val names = (type.titleLg.lineHeight.value + type.body.lineHeight.value).sp.toDp() + 2.dp
                val line = if (hasDiscoveryLine) 30.dp else 0.dp
                val reason = if (reasonLine != null) type.monoXs.lineHeight.toDp() + 2.dp else 0.dp
                names + line + reason
            }

            // Preserve a full seek target and readable timestamps above the pinned buttons.
            val shortPlayer = viewportHeight < 360.dp
            val detailsUnderCover = landscape && shortPlayer && !state.showLyricsPanel
            val inlineRating = !landscape && maxWidth >= 500.dp && viewportHeight <= 480.dp
            val narrowHeader = landscape && maxWidth < 660.dp

            val header: @Composable () -> Unit = {
                Row(
                    modifier = Modifier.reachingOut(17.dp),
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
                                    R.string.player_playing_from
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
                    }
                    if (activeTrackId == null) {
                        Spacer(Modifier.size(48.dp))
                    } else key(activeTrackId) {
                        DotsMenu(
                            label = stringResource(R.string.android_common_more_options_item_cd, pb.title),
                            title = pb.title,
                            subtitle = pb.artist,
                            dotsToEnd = 17.dp,
                        ) {
                            onOpenTrackSoundProfile?.let {
                                MenuEntry(Icons.Rounded.GraphicEq, stringResource(R.string.android_track_sound_title), { it(signalChainText) })
                            }
                            MenuEntry(Icons.AutoMirrored.Rounded.PlaylistAdd, stringResource(R.string.android_common_add_to_playlist), onAddToPlaylist)
                            if (pb.album.isNotBlank()) {
                                MenuEntry(Icons.Rounded.Album, stringResource(R.string.android_comp_go_to_album), onClickTitleOrAlbum)
                            }
                            if (pb.artist.isNotBlank()) {
                                MenuEntry(Icons.Rounded.Person, stringResource(R.string.android_comp_go_to_artist), onClickArtist)
                            }
                            MenuEntry(Icons.Rounded.Share, stringResource(R.string.android_comp_share_household), onShareTrack)
                        }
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
                            PlaybackDeviceLabel(controlledDevice, pb.isPlaying, away, Modifier.weight(1f))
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
                UndoNoticeBar(
                    notice = state.undoNotice.takeUnless { state.showQueueSheet },
                    onUndo = queueActions.onUndo,
                    modifier = Modifier.overContent(top = 4.dp),
                )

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
                                text = if (preview) previewHint else signalChainText,
                                style = type.monoXs,
                                color = colors.textSecondary,
                                modifier = Modifier
                                    .verticalScroll(rememberScrollState())
                                    .padding(horizontal = 10.dp, vertical = 8.dp),
                            )
                        }
                    }
                }

                val discoveryTag: @Composable (Modifier) -> Unit = { tagModifier ->
                    Box(tagModifier.height(24.dp), contentAlignment = Alignment.CenterStart) {
                        if (pb.isPendingDiscovery) {
                            Surface(
                                onClick = togglePreviewInfo,
                                color = colors.accentSurface,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
                                modifier = Modifier
                                    .fillMaxHeight()
                                    .semantics { contentDescription = "$discoveryLine. $previewHint" },
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 10.dp),
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Icon(DecisionIcons.Sparkles, null, tint = colors.accentText, modifier = Modifier.size(12.dp))
                                    Text(
                                        text = discoveryLine.uppercase(),
                                        style = type.monoXs,
                                        color = colors.accentText,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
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
                            Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
                                SyncedLyricsPanel(
                                    state = state,
                                    playbackPositionMs = playbackPositionMs,
                                    onSeekTo = onSeekTo,
                                    onFetchLyrics = onFetchLyrics,
                                    modifier = Modifier
                                        .weight(1f)
                                        .fillMaxWidth()
                                        .padding(vertical = 6.dp),
                                )
                                if (hasDiscoveryLine) discoveryTag(Modifier)
                            }
                        } else {
                            var artDragX by remember(pb.currentTrackId) { mutableFloatStateOf(0f) }
                            val artworkSize = computeNowPlayingArtworkSizeDp(
                                availableWidthDp = maxWidth.value,
                                availableHeightDp = maxHeight.value,
                                hasLineBelow = hasDiscoveryLine && !artBesideTitle,
                                maxSizeDp = maxArtworkDp,
                            ).dp.coerceAtLeast(if (artBesideTitle) minOf(maxHeight, SmallCover) else 0.dp)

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
                                    verticalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    if (artworkSize >= SmallCover) {
                                        TrackArtwork(
                                            coverArtId = pb.coverArtId,
                                            artAuthority = artAuthority,
                                            fallbackTitle = pb.title,
                                            size = artworkSize,
                                            modifier = Modifier.testTag("NowPlayingCover"),
                                            shape = SoulbeetShapes.lg,
                                        )
                                    }
                                    if (hasDiscoveryLine && !artBesideTitle) discoveryTag(Modifier)
                                }
                            }
                        }
                    }
                }

                // --- Track details: title, artist, album, badges ---
                val trackInfo: @Composable () -> Unit = {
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
                        val artistStyle = if (shortPlayer) type.bodySm else type.body
                        PlaybackNoticeLine(
                            notice = pb.notice,
                            song = pb.title,
                            style = if (detailsUnderCover) artistStyle.copy(textAlign = TextAlign.Center) else artistStyle,
                            maxLines = if (shortPlayer) 1 else 2,
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                val hasAlbum = pb.album.isNotBlank()
                                Text(
                                    text = pb.artist.ifBlank {
                                        stringResource(if (activeTrackId == null) R.string.android_player_pick_track else R.string.android_common_unknown_artist)
                                    },
                                    style = artistStyle,
                                    color = colors.textSecondary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier
                                        .widthInShare(if (hasAlbum) 0.6f else 1f)
                                        .clip(SoulbeetShapes.xs)
                                        .clickable(enabled = pb.artist.isNotBlank() && pb.notice == null, onClick = onClickArtist),
                                )
                                if (hasAlbum) {
                                    Text("·", style = artistStyle, color = colors.textSecondary, modifier = Modifier.clearAndSetSemantics {})
                                    Text(
                                        text = pb.album,
                                        style = artistStyle,
                                        color = colors.textSecondary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier
                                            .weight(1f, fill = false)
                                            .clip(SoulbeetShapes.xs)
                                            .clickable(enabled = activeTrackId != null && pb.notice == null, onClick = onClickTitleOrAlbum),
                                    )
                                }
                                if (pb.isOfflineCached && !artBesideTitle) CachedBadge()
                            }
                        }
                        if (hasDiscoveryLine && artBesideTitle) discoveryTag(Modifier.padding(vertical = 2.dp))
                        reasonLine?.let { reason ->
                            Text(
                                text = reason.uppercase(),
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
                        // Beside the cover the names need the whole line.
                        showCached = pb.isOfflineCached && artBesideTitle,
                        onToggleCodecInfo = {
                            if (onOpenTrackSoundProfile != null) {
                                showCodecInfo = false
                                showPreviewInfo = false
                                onOpenTrackSoundProfile(signalChainText)
                            } else {
                                val next = !showCodecInfo
                                showCodecInfo = next
                                if (next) {
                                    showPreviewInfo = false
                                    if (state.notice != null) onDismissNotice()
                                }
                            }
                        },
                        onSeekTo = onSeekTo,
                    )
                }
                val song = state.playingSong
                val rating: @Composable () -> Unit = {
                    StarStrip(
                        rating = pb.userRating,
                        onRate = onRate,
                        buttonSize = starButtonSize,
                        enabled = song == null || !state.isDecisionOff(song),
                    )
                }
                val curation: @Composable () -> Unit = curation@{
                    if (song == null) return@curation
                    val off = state.isDecisionOff(song)
                    if (inlineRating) {
                        // A short, wide square can fit both groups without cutting a row in half.
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(16.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            DiscoveryCurationRow(song, DecisionSize.WORDS, Modifier.weight(1f), off)
                            rating()
                        }
                    } else {
                        DiscoveryCurationRow(song, DecisionSize.WORDS, Modifier.fillMaxWidth(), off)
                    }
                }
                val ratingBelow: @Composable () -> Unit = {
                    if (song != null && !inlineRating) {
                        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { rating() }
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

                // Transport and utilities stay pinned. Volume joins them when space permits.
                val pinnedControls: @Composable () -> Unit = {
                    // Primary Transport Controls
                    Row(
                        // The drawn icons end on the margin, not their buttons.
                        modifier = Modifier.reachingOut((sideButtonSize - sideIconSize) / 2 + sideIconSize / 6),
                        horizontalArrangement = Arrangement.SpaceBetween,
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
                        val play = playControl(pb.notice, pb.title, showPause)
                        val showBufferingRing = !isRemote && !play.waiting && (pb.isBuffering || pb.isSeekPending)
                        Surface(
                            onClick = {
                                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                play.press(onTogglePlayPause, onRecover)
                            },
                            enabled = play.enabled,
                            color = if (activeTrackId == null && pb.queueTrackIds.isEmpty()) colors.surfaceHighest else colors.leafSolid,
                            shape = CircleShape,
                            modifier = Modifier.size(playButtonSize).alpha(play.alpha),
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
                                PlayControlIcon(
                                    control = play,
                                    tint = if (activeTrackId == null && pb.queueTrackIds.isEmpty()) colors.textSecondary else colors.leafInk,
                                    size = playIconSize,
                                )
                            }
                        }
                        IconButton(onClick = onSkipNext, enabled = !away, modifier = Modifier.size(skipButtonSize)) {
                            Icon(
                                imageVector = Icons.Filled.SkipNext,
                                contentDescription = stringResource(R.string.android_player_next_cd),
                                tint = colors.textPrimary,
                                modifier = Modifier.size(skipIconSize).alpha(if (away) SWITCHED_OFF_ALPHA else 1f),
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
                                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    curation()
                                    ratingBelow()
                                }
                                if (scrollRemoteControls) volumeControls()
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
                        ArtworkOverDetailsLayout(
                            viewportHeight = maxHeight,
                            keepActionsTogether = artBesideTitle && activeTrackId != null,
                            minArtHeight = when {
                                state.showLyricsPanel -> 180.dp
                                // Never less than the text beside it, which would push the buttons down.
                                artBesideTitle -> maxOf(SmallCover, textBesideCover)
                                hasDiscoveryLine -> 114.dp
                                else -> 80.dp
                            },
                            modifier = Modifier
                                .fillMaxWidth()
                                .verticalScroll(rememberScrollState()),
                            art = {
                                BoxWithConstraints(Modifier.fillMaxWidth()) {
                                    if (artBesideTitle) {
                                        val maxEdge = if (maxWidth < 320.dp) 84.dp else NOW_PLAYING_TWO_PANE_MAX_ARTWORK_DP.dp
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
                                Box(Modifier.padding(top = sectionGap, bottom = if (inlineRating) 0.dp else 4.dp)) { curation() }
                            },
                            below = {
                                Column(verticalArrangement = Arrangement.spacedBy(sectionGap)) {
                                    ratingBelow()
                                    if (scrollRemoteControls) volumeControls()
                                }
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
        QueueSheet(
            state = state,
            artAuthority = artAuthority,
            actions = queueActions,
            onDismissNotice = onDismissNotice,
            onDismiss = onDismissQueue,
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
                // The first and the last end on the margin.
                start: Dp = 4.dp,
                end: Dp = 4.dp,
            ) {
                if (iconsOnly) {
                    IconButton(onClick = onClick, modifier = Modifier.size(48.dp)) {
                        Icon(icon, if (badge == null) label else "$label $badge", tint = tint)
                    }
                } else {
                    TextButton(
                        onClick = onClick,
                        contentPadding = PaddingValues(start = start, end = end, top = 4.dp, bottom = 4.dp),
                        modifier = modifier.heightIn(min = 48.dp),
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
                start = 0.dp,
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
                end = 0.dp,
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
private fun CachedBadge() {
    val colors = LocalSoulbeetColors.current
    Surface(color = colors.leafSurface, shape = SoulbeetShapes.full) {
        Text(
            text = stringResource(R.string.android_player_cached_upper),
            style = LocalSoulbeetTypography.current.monoXs,
            color = colors.leafText,
            maxLines = 1,
            softWrap = false,
            modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
        )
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
    showCached: Boolean,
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
            Row(
                modifier = Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    onClick = onToggleCodecInfo,
                    // Give the seek row its full touch target without taking height from the cover.
                    modifier = Modifier.heightIn(max = 36.dp).weight(1f, fill = false),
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
                if (showCached) CachedBadge()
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

@Composable
private fun ConnectAction(
    label: String,
    onClick: () -> Unit,
    color: Color,
    contentColor: Color,
    border: BorderStroke? = null,
    icon: ImageVector? = null,
) {
    Surface(
        onClick = onClick,
        color = color,
        contentColor = contentColor,
        shape = SoulbeetShapes.full,
        border = border,
        modifier = Modifier.widthIn(min = 104.dp),
    ) {
        Row(
            modifier = Modifier.heightIn(min = 32.dp).padding(horizontal = 12.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) {
                Icon(icon, contentDescription = null, modifier = Modifier.size(16.dp))
            }
            Text(label, style = LocalSoulbeetTypography.current.monoXs, textAlign = TextAlign.Center)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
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
    onDismissNotice: () -> Unit = {},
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
    val away = state.awayDevice != null
    val hasLocalQueue = state.playback.currentTrackId != null || state.playback.queueTrackIds.isNotEmpty()
    val hasRemoteQueue = state.isRemoteControlling && state.controlledSnapshot?.hasTransferableContent() == true
    val canTransfer = hasLocalQueue || hasRemoteQueue
    val hasOtherActive = connect?.activeDeviceId != null && connect.activeDeviceId != selfId
    val shortScreen = LocalConfiguration.current.screenHeightDp < 360

    var editingSelfName by rememberSaveable { mutableStateOf(false) }
    var draftDeviceName by rememberSaveable(state.config.deviceName) { mutableStateOf(state.config.deviceName) }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(state.notice, onDismissNotice)
        PlayerSheetSystemBars()
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .displayCutoutPadding()
                .imePadding()
                .then(if (!isConnected) Modifier.verticalScroll(rememberScrollState()) else Modifier)
                .padding(horizontal = 20.dp)
                .padding(bottom = if (shortScreen) 0.dp else 28.dp),
            verticalArrangement = Arrangement.spacedBy(if (shortScreen) 6.dp else 14.dp),
        ) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    stringResource(R.string.android_connect_title),
                    style = type.titleMd,
                    color = colors.textPrimary,
                    modifier = Modifier.align(Alignment.CenterVertically).padding(end = 8.dp),
                )
                Surface(
                    color = if (isConnected) colors.leafSurface else colors.surface,
                    shape = SoulbeetShapes.full,
                    modifier = Modifier.align(Alignment.CenterVertically),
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
                    // Show the new control summary instead of anchoring the list to the previous device.
                    val deviceListState = key(controlledDevice?.deviceId) { rememberLazyListState() }
                    LazyColumn(
                        state = deviceListState,
                        modifier = Modifier
                            .fillMaxWidth()
                            .weight(1f, fill = false),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        if (controlledDevice != null) {
                            item {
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
                                                text = stringResource(
                                                    if (away) R.string.player_connect_reconnecting else R.string.android_player_controlling,
                                                    controlledDevice.name,
                                                ),
                                                style = type.bodySm,
                                                color = colors.leafText,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        EqualWidthActions {
                                            ConnectAction(
                                                label = stringResource(R.string.android_connect_play_phone),
                                                onClick = onClaimActive,
                                                color = colors.leafSolid,
                                                contentColor = colors.leafInk,
                                            )
                                            ConnectAction(
                                                label = stringResource(R.string.android_connect_use_local),
                                                onClick = onUseLocal,
                                                color = colors.surface,
                                                contentColor = colors.textPrimary,
                                                border = BorderStroke(1.dp, colors.borderDefault),
                                            )
                                        }
                                    }
                                }
                            }
                        }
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
                                            FlowRow(
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                                verticalArrangement = Arrangement.spacedBy(2.dp),
                                            ) {
                                                Text(
                                                    text = dev.name,
                                                    style = type.body,
                                                    color = colors.textPrimary,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.align(Alignment.CenterVertically),
                                                )
                                                if (isSelf) {
                                                    Text(
                                                        text = stringResource(R.string.android_connect_this_device),
                                                        style = type.monoXs,
                                                        color = colors.textMuted,
                                                        modifier = Modifier.align(Alignment.CenterVertically),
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

                                    if (isSelf && controlledDevice == null && !hasOtherActive) {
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
                                    } else if (isSelf) {
                                        EqualWidthActions {
                                            ConnectAction(
                                                label = stringResource(R.string.android_player_play_here),
                                                onClick = onClaimActive,
                                                color = colors.leafSolid,
                                                contentColor = colors.leafInk,
                                            )
                                            if (controlledDevice != null) {
                                                ConnectAction(
                                                    label = stringResource(R.string.android_player_local),
                                                    onClick = onUseLocal,
                                                    color = colors.surfaceHigh,
                                                    contentColor = colors.textPrimary,
                                                    border = BorderStroke(1.dp, colors.borderDefault),
                                                )
                                            }
                                        }
                                    } else {
                                        EqualWidthActions {
                                            ConnectAction(
                                                label = stringResource(
                                                    if (isControlled) {
                                                        R.string.android_connect_badge_controlling
                                                    } else {
                                                        R.string.android_connect_action_control
                                                    },
                                                ),
                                                onClick = { onControlRemote(dev.deviceId) },
                                                color = if (isControlled) colors.leafSolid else colors.surfaceHigh,
                                                contentColor = if (isControlled) colors.leafInk else colors.leafText,
                                                border = if (isControlled) {
                                                    null
                                                } else {
                                                    BorderStroke(1.dp, colors.leafText.copy(alpha = 0.45f))
                                                },
                                                icon = if (isControlled) Icons.Filled.CastConnected else Icons.Filled.Cast,
                                            )
                                            if (!isControlled && canTransfer) {
                                                ConnectAction(
                                                    label = stringResource(R.string.android_connect_action_transfer),
                                                    onClick = { onTransferTo(dev.deviceId) },
                                                    color = colors.accentSurface,
                                                    contentColor = colors.accentText,
                                                    border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f)),
                                                    icon = Icons.Filled.SwapHoriz,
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
