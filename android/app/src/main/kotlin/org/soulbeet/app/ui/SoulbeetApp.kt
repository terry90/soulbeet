package org.soulbeet.app.ui

import android.app.Activity
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Cast
import androidx.compose.material.icons.filled.CastConnected
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.outlined.FavoriteBorder
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.StateFlow
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.LibraryTracksQueue
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.PlaybackOrigin
import org.soulbeet.app.R
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.withoutLeavingSongs
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.CatalogNoticeActions
import org.soulbeet.app.ui.components.CompactStarBadge
import org.soulbeet.app.ui.components.AlbumDeleteGuardSheet
import org.soulbeet.app.ui.components.LocalPageEnd
import org.soulbeet.app.ui.components.MultiListenerGuardSheet
import org.soulbeet.app.ui.components.MiniPlayerMint
import org.soulbeet.app.ui.components.PickNoticeCard
import org.soulbeet.app.ui.components.PickNoticePopup
import org.soulbeet.app.ui.components.PlayControlIcon
import org.soulbeet.app.ui.components.PlaybackDeviceLabel
import org.soulbeet.app.ui.components.PlaybackNoticeLine
import org.soulbeet.app.ui.components.PlaybackSeekBar
import org.soulbeet.app.ui.components.SeamLightBar
import org.soulbeet.app.ui.components.SoulbeetPixelLogo
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.components.hidesSongTools
import org.soulbeet.app.ui.components.playControl
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.app.ui.screens.AddToPlaylistSheet
import org.soulbeet.app.ui.screens.AlbumEditionsSheet
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.ConnectDevicesSheet
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.app.ui.screens.DirectSearchActions
import org.soulbeet.app.ui.screens.DirectSearchPage
import org.soulbeet.app.ui.screens.DiscoverScreen
import org.soulbeet.app.ui.screens.DiscoveryMixSettings
import org.soulbeet.app.ui.screens.DownloadOptionsSheet
import org.soulbeet.app.ui.screens.ForegroundShareBannerCard
import org.soulbeet.app.ui.screens.HomeScreen
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.app.ui.screens.LinkDeviceSheet
import org.soulbeet.app.ui.screens.MixDetailSheet
import org.soulbeet.app.ui.screens.MoodBar
import org.soulbeet.app.ui.screens.NotificationsInboxSheet
import org.soulbeet.app.ui.screens.NowPlayingSheet
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.app.ui.screens.OnboardingScreen
import org.soulbeet.app.ui.screens.RemoteAlbumDetailSheet
import org.soulbeet.app.ui.screens.RemoteArtistDetailSheet
import org.soulbeet.app.ui.screens.RemoteSongSheet
import org.soulbeet.app.ui.screens.SearchMore
import org.soulbeet.app.ui.screens.SearchScreen
import org.soulbeet.app.ui.screens.SearchTopBar
import org.soulbeet.app.ui.screens.SettingsSheet
import org.soulbeet.app.ui.screens.ShareBottomSheet
import org.soulbeet.app.ui.screens.ShareCaptureSheet
import org.soulbeet.app.ui.screens.ShareHistorySheet
import org.soulbeet.app.ui.screens.SharedBatchSheet
import org.soulbeet.app.ui.screens.TrackSoundSheet
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.app.ui.screens.whyHeld
import org.soulbeet.media.FailureAction
import kotlin.math.abs

@Composable
fun SoulbeetApp(
    viewModel: MainViewModel,
    onLaunchCustomTab: (String) -> Unit = {},
    onPromptNotificationPermissionOnce: () -> Unit = {},
) {
    val everything by viewModel.uiState.collectAsStateWithLifecycle()
    val state by remember { derivedStateOf { everything.withoutLeavingSongs() } }
    val pairingState by viewModel.pairingState.collectAsStateWithLifecycle()
    val oidcState by viewModel.oidcState.collectAsStateWithLifecycle()
    val shareCaptureState by viewModel.shareCaptureState.collectAsStateWithLifecycle()
    val vibeStudioState by viewModel.vibeStudioState.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val oledMode = state.config.oledMode
    LaunchedEffect(oledMode) {
        (context as? Activity)?.window?.decorView?.setBackgroundColor(
            if (oledMode) android.graphics.Color.BLACK else 0xFF0F0518.toInt(),
        )
    }
    LaunchedEffect(state.isBooting, state.config.isConfigured, state.shareNotificationPreferenceLoaded) {
        if (!state.isBooting && state.config.isConfigured && state.shareNotificationPreferenceLoaded &&
            state.shareNotificationsEnabled
        ) {
            onPromptNotificationPermissionOnce()
        }
    }

    SoulbeetTheme(oledMode = oledMode) {
        val colors = LocalSoulbeetColors.current
        val type = LocalSoulbeetTypography.current

        when {
            state.isBooting -> {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(colors.canvas),
                    contentAlignment = Alignment.Center,
                ) {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        SoulbeetPixelLogo(size = 64.dp)
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(28.dp),
                        )
                    }
                }
            }

            !state.config.isConfigured -> {
                OnboardingScreen(
                    initialServerUrl = state.config.serverUrl,
                    connecting = state.connecting,
                    failed = state.failedSignIn,
                    pairingState = pairingState,
                    oidcState = oidcState,
                    hasPendingSharedLink = shareCaptureState.pendingSharedTextWhileSignedOut != null,
                    onServerUrlChanged = viewModel::probeServerSsoOptions,
                    onRetryOptions = viewModel::retrySignInOptions,
                    onOpenQrScanner = { _ -> viewModel.openQrScanner() },
                    onDismissQrScanner = viewModel::dismissQrScanner,
                    onQrScanned = viewModel::onQrScanned,
                    onRedeemManualCode = viewModel::redeemManualPairingCode,
                    onConfirmCleartextQr = viewModel::confirmCleartextQrRedemption,
                    onDismissCleartextQr = viewModel::dismissCleartextQrRedemption,
                    onStartSsoSignIn = { url -> viewModel.startNativeSsoSignIn(url, onLaunchCustomTab) },
                    onConnectPassword = viewModel::connectWithPassword,
                    onConnectToken = viewModel::connectWithToken,
                )
            }

            state.isCompletingInitialSync -> {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(colors.canvas),
                    contentAlignment = Alignment.Center,
                ) {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        SoulbeetPixelLogo(size = 64.dp)
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(28.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_home_syncing_library),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
            }

            else -> {
                MainStudioShell(
                    state = state,
                    vibeStudioState = vibeStudioState,
                    viewModel = viewModel,
                )
            }
        }

        if (state.config.isConfigured && shareCaptureState.isOpen) {
            ShareCaptureSheet(
                state = shareCaptureState,
                onDismiss = viewModel::dismissShareCapture,
                onRetry = viewModel::retryShareCapture,
                onSearchFallback = viewModel::searchFromShareCapture,
                onPlayTrackNow = viewModel::playSharedTrackNow,
                onAddOwnedTrackToQueue = viewModel::addOwnedSharedTrackToQueue,
                onAddTrackToLibrary = viewModel::addSharedTrackToLibrary,
                playlistImport = viewModel.playlistImport,
            )
        }
    }
}

@Composable
internal fun StudioScaffold(
    topBar: @Composable () -> Unit,
    bottomBar: @Composable () -> Unit,
    content: @Composable (PaddingValues) -> Unit,
) {
    val direction = LocalLayoutDirection.current
    val ime = WindowInsets.ime.asPaddingValues().calculateBottomPadding()
    val height = LocalConfiguration.current.screenHeightDp.dp
    Scaffold(
        containerColor = LocalSoulbeetColors.current.canvas,
        contentWindowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal),
        topBar = {
            if (ime > 0.dp && height - ime < 180.dp) {
                Spacer(Modifier.statusBarsPadding())
            } else {
                topBar()
            }
        },
        bottomBar = bottomBar,
    ) { padding ->
        Box(
            Modifier.padding(
                start = padding.calculateStartPadding(direction),
                top = padding.calculateTopPadding(),
                end = padding.calculateEndPadding(direction),
            ),
        ) {
            content(PaddingValues(bottom = maxOf(ime, padding.calculateBottomPadding())))
        }
    }
}

/** Above the lowest bar of the page, whichever bars it has. */
internal fun Modifier.undoNoticePlace(page: PaddingValues): Modifier =
    padding(start = 16.dp, end = 16.dp, bottom = page.calculateBottomPadding() + 16.dp)

@Composable
private fun MainStudioShell(
    state: AppUiState,
    vibeStudioState: org.soulbeet.app.data.VibeStudioUiState,
    viewModel: MainViewModel,
) {
    val context = LocalContext.current
    val hasMiniPlayer = state.effectivePlayback.currentTrackId != null || state.isRemoteControlling
    val sourcePick by viewModel.sourcePicks.shown.collectAsStateWithLifecycle()
    val pickNotice by viewModel.sourcePicks.notice.collectAsStateWithLifecycle()
    val direct by viewModel.direct.ui.collectAsStateWithLifecycle()
    val isDirect = direct.isOpen && state.selectedTab == AppTab.SEARCH
    // Known before its page opens, so that nothing has to move there.
    val asksServices = state.selectedTab == AppTab.SEARCH && state.config.isConfigured && !state.config.offlineOnly
    LaunchedEffect(asksServices) { if (asksServices) viewModel.direct.lookForServices() }
    // The bar of Direct search, which nothing may cover.
    var directBar by remember { mutableStateOf(0.dp) }
    val viewTransfers = { viewModel.setShowTransfersSheet(true) }
    val links = LocalUriHandler.current
    val catalogActions = remember(viewModel, links, viewTransfers) {
        CatalogActions(
            pressSong = viewModel::pressRemoteTrack,
            pressAlbum = viewModel::pressRemoteAlbum,
            getSong = viewModel::getRemoteTrack,
            getAlbum = viewModel::downloadRemoteAlbum,
            chooseSong = viewModel::openDownloadOptions,
            chooseAlbum = viewModel::openDownloadOptions,
            openSong = viewModel::openRemoteTrack,
            openAlbum = viewModel::openRemoteAlbumHere,
            openArtist = viewModel::openRemoteArtist,
            openArtistNamed = viewModel::openRemoteArtistNamed,
            viewTransfers = viewTransfers,
            checkFolder = viewModel::checkFolder,
            openFolderSettings = {
                // The folder is chosen on the website, and asked for again on the way back.
                val server = SoulbeetApiClient.normalizeBaseUrl(viewModel.uiState.value.config.serverUrl)
                runCatching { links.openUri("$server/settings?tab=library") }
            },
        )
    }

    val hasOpenOverlay = vibeStudioState.hasOpenModal ||
        sourcePick != null ||
        state.sharedBatch.isOpen ||
        state.notificationsInbox.isOpen ||
        state.shareHistory.isOpen ||
        state.shareSheet != null ||
        state.albumDeletion != null ||
        state.albumEditions != null ||
        state.songRemoval != null ||
        state.remoteAlbumDetail != null ||
        state.remoteArtistDetail != null ||
        state.remoteSongDetail != null ||
        state.addToPlaylist != null ||
        state.selectedContainer != null ||
        state.selectedMixDetail != null ||
        state.showChangePasswordDialog ||
        state.showSettingsSheet ||
        state.showTransfersSheet ||
        state.showConnectSheet ||
        state.showQueueSheet ||
        state.showNowPlayingSheet ||
        state.showAllMomentsSheet ||
        state.showTimeCapsulesSheet ||
        state.showCultureEditor

    BackHandler(enabled = hasOpenOverlay) {
        when {
            vibeStudioState.soundSheetSeed != null -> viewModel.dismissTrackSoundSheet()
            vibeStudioState.showSaveMixSheet || vibeStudioState.editingMix != null -> viewModel.dismissLivingMixEditor()
            sourcePick != null ->
                if (state.showTransfersSheet) viewModel.setShowTransfersSheet(false) else viewModel.sourcePicks.hide()
            state.addToPlaylist != null -> viewModel.dismissAddToPlaylist()
            state.sharedBatch.isOpen -> viewModel.closeSharedBatch()
            state.notificationsInbox.isOpen -> viewModel.closeNotificationsInbox()
            state.shareHistory.isOpen -> viewModel.closeShareHistory()
            state.shareSheet != null -> if (!state.shareSheet.isSubmitting) viewModel.closeShareSheet()
            state.albumEditions != null -> viewModel.dismissAlbumEditions()
            state.albumDeletion != null -> if (!state.albumDeleteInFlight) viewModel.dismissAlbumGuardSheet()
            state.songRemoval != null -> viewModel.dismissGuardSheet()
            state.remoteSongDetail != null -> viewModel.closeRemoteTrack()
            state.remoteAlbumDetail != null -> viewModel.closeRemoteAlbum()
            state.remoteArtistDetail != null -> viewModel.closeRemoteArtist()
            state.selectedContainer != null -> viewModel.closeContainerDetail()
            state.selectedMixDetail != null -> viewModel.closeMixDetail()
            state.showChangePasswordDialog -> if (!state.passwordChangeInFlight) viewModel.dismissChangePasswordDialog()
            state.showSettingsSheet -> viewModel.setShowSettingsSheet(false)
            state.showTransfersSheet -> viewModel.setShowTransfersSheet(false)
            state.showConnectSheet -> viewModel.setShowConnectSheet(false)
            state.showQueueSheet -> viewModel.setShowQueueSheet(false)
            state.showLyricsPanel && state.showNowPlayingSheet -> viewModel.setShowLyricsPanel(false)
            state.showNowPlayingSheet -> viewModel.setShowNowPlayingSheet(false)
            state.showAllMomentsSheet -> viewModel.setShowAllMomentsSheet(false)
            state.showTimeCapsulesSheet -> viewModel.setShowTimeCapsulesSheet(false)
            state.showCultureEditor -> viewModel.setShowCultureEditor(false)
        }
    }

    StudioScaffold(
        topBar = {
            val hasSiblingConnectDevices = !state.config.offlineOnly &&
                (state.connectState?.devices?.count { it.deviceId != state.config.deviceId } ?: 0) > 0
            val showConnectAction = !state.config.offlineOnly && (state.isRemoteControlling || hasSiblingConnectDevices)
            if (isDirect) {
                // The page has its own head.
                Spacer(Modifier.statusBarsPadding())
                return@StudioScaffold
            }
            if (state.selectedTab == AppTab.SEARCH) {
                SearchTopBar(
                    query = state.searchQuery,
                    offlineOnly = state.config.offlineOnly,
                    busy = state.isSearching || state.catalog.isRunning,
                    onQueryChange = viewModel::onSearchQueryChanged,
                    onSubmit = viewModel::submitSearch,
                ) {
                    SearchMore(
                        offlineOnly = state.config.offlineOnly,
                        unreadNotifications = state.unreadNotificationCount,
                        activeTransfers = state.activeTransfersCount,
                        needsAttentionTransfers = state.needsAttentionTransfersCount,
                        showConnectAction = showConnectAction,
                        isRemoteControlling = state.isRemoteControlling,
                        onDirectSearch = viewModel::openDirectSearch,
                        onOpenConnect = { viewModel.setShowConnectSheet(true) },
                        onOpenNotifications = viewModel::openNotificationsInbox,
                        onOpenTransfers = { viewModel.setShowTransfersSheet(true) },
                        onToggleOffline = viewModel::toggleOfflineOnly,
                        onOpenSettings = { viewModel.setShowSettingsSheet(true) },
                    )
                }
                return@StudioScaffold
            }
            SoulbeetTopAppBar(
                title = stringResource(state.selectedTab.labelRes()),
                offlineOnly = state.config.offlineOnly,
                unreadNotifications = state.unreadNotificationCount,
                activeTransfers = state.activeTransfersCount,
                needsAttentionTransfers = state.needsAttentionTransfersCount,
                showConnectAction = showConnectAction,
                isRemoteControlling = state.isRemoteControlling,
                onOpenConnect = { viewModel.setShowConnectSheet(true) },
                onOpenNotifications = viewModel::openNotificationsInbox,
                onOpenTransfers = { viewModel.setShowTransfersSheet(true) },
                onToggleOffline = viewModel::toggleOfflineOnly,
                onOpenSettings = { viewModel.setShowSettingsSheet(true) },
            )
        },
        bottomBar = {
            val online = state.config.isConfigured && !state.config.offlineOnly
            val shapingMood = state.selectedTab == AppTab.DISCOVER &&
                vibeStudioState.discoverMode == DiscoverStudioMode.PLAY_A_MOOD
            Column(Modifier.fillMaxWidth()) {
                val safeEdges = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)
                if (shapingMood) {
                    MoodBar(
                        stage = vibeStudioState.moodStage(online),
                        online = online,
                        starting = vibeStudioState.startingMood != null,
                        editing = vibeStudioState.tuningMix != null,
                        onPlay = { viewModel.playMood() },
                        onRetry = viewModel::retryMood,
                        onReset = viewModel::resetMoodFilter,
                        onSave = viewModel::openSaveLivingMixSheet,
                        modifier = Modifier.windowInsetsPadding(safeEdges),
                    )
                }

                StudioBottomPanel(
                    selectedTab = state.selectedTab,
                    onSelectTab = viewModel::selectTab,
                    artAuthority = viewModel.artAuthority,
                    coverArtId = state.effectivePlayback.coverArtId,
                    showPlayer = hasMiniPlayer,
                ) { onArtworkTint ->
                    MiniPlayer(
                        state = state,
                        onArtworkTint = onArtworkTint,
                        playbackPositionMs = viewModel.playbackPositionMs,
                        artAuthority = viewModel.artAuthority,
                        onExpand = { viewModel.setShowNowPlayingSheet(true) },
                        onOpenConnect = { viewModel.setShowConnectSheet(true) },
                        onTogglePlayPause = viewModel::togglePlayPause,
                        onRecover = viewModel::recoverPlayback,
                        onSeekTo = viewModel::seekTo,
                        onSkipNext = viewModel::skipNext,
                        onSkipPrevious = viewModel::skipPrevious,
                        onContextAction = {
                            val pb = state.effectivePlayback
                            val id = pb.currentTrackId ?: return@MiniPlayer
                            if (pb.isPendingDiscovery) {
                                viewModel.keepDiscoveryTrack(
                                    trackId = id,
                                    discoveryTrackId = state.effectiveDiscoveryInfo?.id,
                                    title = pb.title,
                                )
                            } else {
                                viewModel.toggleStarTrack(id, pb.isStarred)
                            }
                        },
                    )
                }
            }
        },
    ) { contentPadding ->
        CompositionLocalProvider(LocalPageEnd provides contentPadding.calculateBottomPadding()) {
            when (state.selectedTab) {
                AppTab.HOME -> {
                    val quickPlayLabel = stringResource(R.string.android_home_quick_play)
                    HomeScreen(
                        state = state,
                        artAuthority = viewModel.artAuthority,
                        bottomContentPadding = contentPadding,
                        onResumeItem = viewModel::resumeItem,
                        onOpenMix = viewModel::openMixDetail,
                        onPlayMix = viewModel::playContextualMix,
                        onOpenTriage = { viewModel.selectTab(AppTab.DISCOVER) },
                        onOpenPlaylist = viewModel::openPlaylistDetail,
                        onPlayTrack = { track -> viewModel.playTrack(track, sourceLabel = quickPlayLabel) },
                        onStarTrack = { track -> viewModel.toggleStarTrack(track.id, track.starred) },
                        onAddToPlaylist = viewModel::openAddToPlaylist,
                        onShareTrack = viewModel::openShareTrack,
                        onPlayNextTrack = viewModel::enqueueTrackNext,
                        onAddTrackToQueue = viewModel::enqueueTrackLast,
                        onStartTrackRadio = viewModel::startTrackRadioForTrack,
                        onSoundProfileTrack = viewModel::openTrackSoundProfile,
                        onGoToTrackAlbum = viewModel::openAlbumForTrack,
                        onGoToTrackArtist = viewModel::openArtistForTrack,
                        onTriggerSync = { viewModel.triggerManualSync() },
                    )
                }

                AppTab.DISCOVER -> DiscoverScreen(
                    state = state,
                    artAuthority = viewModel.artAuthority,
                    bottomContentPadding = contentPadding,
                    onOpenMix = viewModel::openMixDetail,
                    onPlayMix = viewModel::playContextualMix,
                    onRefreshDiscover = viewModel::refreshDiscoverNow,
                    onPreviewTriageCard = viewModel::playTriageFrom,
                    onKeepTriageCard = { card ->
                        val songId = card.discovery.songId ?: return@DiscoverScreen
                        viewModel.keepDiscoveryTrack(songId, card.discovery.id, card.discovery.title)
                    },
                    onDropTriageCard = { card ->
                        val songId = card.discovery.songId ?: return@DiscoverScreen
                        viewModel.dropDiscoveryTrackWithUndo(
                            trackId = songId,
                            title = card.discovery.title,
                            discoveryTrackId = card.discovery.id,
                        )
                    },
                    onOpenCultureEditor = { viewModel.setShowCultureEditor(true) },
                    onDismissCultureEditor = { viewModel.setShowCultureEditor(false) },
                    onSaveCultureProfile = viewModel::updateCultureProfile,
                    onRetryCultureProfile = viewModel::retryCultureProfile,
                    onOpenAllMoments = { viewModel.setShowAllMomentsSheet(true) },
                    onDismissAllMoments = { viewModel.setShowAllMomentsSheet(false) },
                    onOpenTimeCapsules = { viewModel.setShowTimeCapsulesSheet(true) },
                    onDismissTimeCapsules = { viewModel.setShowTimeCapsulesSheet(false) },
                    onLoadInlineMixPreview = viewModel::loadInlineMixPreview,
                    onPlayMixTrackAt = viewModel::playMixTrackAt,
                    onStarTrack = { track -> viewModel.toggleStarTrack(track.id, track.starred) },
                    onAddToPlaylist = viewModel::openAddToPlaylist,
                    onShareTrack = viewModel::openShareTrack,
                    onDismissNotice = viewModel::dismissNotice,
                    liveWeatherLocationEnabled = state.liveWeatherLocationEnabled,
                    onToggleLiveWeatherLocation = viewModel::setLiveWeatherLocationEnabled,
                    onShowMessage = viewModel::showMessage,
                    vibeState = vibeStudioState,
                    onSelectDiscoverMode = viewModel::selectDiscoverStudioMode,
                    onApplyMoodPreset = viewModel::applyMoodPreset,
                    onQuickPlayMoodPreset = viewModel::quickPlayMoodPreset,
                    onUpdateMoodFilter = viewModel::updateMoodFilter,
                    onResetMoodFilter = viewModel::resetMoodFilter,
                    onPlayMoodPreviewTrack = viewModel::playMoodPreviewTrack,
                    onClearTuningLivingMix = viewModel::clearTuningLivingMix,
                    onDismissLivingMixEditor = viewModel::dismissLivingMixEditor,
                    onSaveVibeAsLivingMix = viewModel::saveVibeAsLivingMix,
                    onUpdateExistingLivingMix = viewModel::updateExistingLivingMix,
                    onSelectLivingMixFilterTab = viewModel::setLivingMixFilterTab,
                    onPlayLivingMixDefinition = viewModel::playLivingMixDefinition,
                    onToggleLivingMixEnabled = viewModel::toggleLivingMixEnabled,
                    onDuplicateLivingMix = viewModel::duplicateBuiltInMix,
                    onEditLivingMix = viewModel::openEditLivingMixSheet,
                    onTuneLivingMix = viewModel::tuneLivingMixInMood,
                    onDeleteLivingMix = viewModel::deleteLivingMix,
                    onJumpYourSoundEra = viewModel::jumpFromYourSoundToEra,
                    onJumpYourSoundStyle = viewModel::jumpFromYourSoundToStyle,
                    onClickRisingArtist = viewModel::openRisingArtistFromYourSound,
                    onRetryLivingMixDefinitions = viewModel::retryLivingMixDefinitions,
                    onRetryYourSoundPortrait = viewModel::retryYourSoundPortrait,
                )

                AppTab.SEARCH -> if (isDirect) {
                    val found by viewModel.direct.picks.shown.collectAsStateWithLifecycle()
                    LaunchedEffect(Unit) { viewModel.direct.cameIntoSight() }
                    DirectSearchPage(
                        direct = direct,
                        words = state.searchQuery,
                        shown = found,
                        held = whyHeld("direct", state.transferSnapshot?.connected == true, state.config.offlineOnly),
                        isAdmin = state.isAdmin,
                        actions = DirectSearchActions(
                            onWords = viewModel::setDirectSearchWords,
                            onClear = viewModel::clearDirectSearch,
                            onSearch = viewModel::searchDirect,
                            onScope = viewModel.direct::setScope,
                            onService = viewModel.direct::toggle,
                            onViewTransfers = viewTransfers,
                            onBack = viewModel::leaveDirectSearch,
                        ),
                        pageEnd = contentPadding.calculateBottomPadding(),
                        takesBack = !hasOpenOverlay,
                        onBarHeight = { directBar = it },
                    )
                } else SearchScreen(
                    state = state,
                    artAuthority = viewModel.artAuthority,
                    bottomContentPadding = contentPadding,
                    onSubmitQuery = viewModel::submitSearch,
                    onClearRecents = viewModel::clearRecentSearches,
                    onSelectFilter = viewModel::setSearchFilter,
                    onPlayTrack = { track -> viewModel.playTrack(track, sourceLabel = "Search") },
                    onStarTrack = { track -> viewModel.toggleStarTrack(track.id, track.starred) },
                    onAddToPlaylist = viewModel::openAddToPlaylist,
                    onShareTrack = viewModel::openShareTrack,
                    onPlayNextTrack = viewModel::enqueueTrackNext,
                    onAddTrackToQueue = viewModel::enqueueTrackLast,
                    onStartTrackRadio = viewModel::startTrackRadioForTrack,
                    onSoundProfileTrack = viewModel::openTrackSoundProfile,
                    onGoToTrackAlbum = viewModel::openAlbumForTrack,
                    onGoToTrackArtist = viewModel::openArtistForTrack,
                    onOpenAlbum = viewModel::openAlbumDetail,
                    onOpenArtist = viewModel::openArtistDetail,
                    onOpenPlaylist = viewModel::openPlaylistDetail,
                    catalog = catalogActions,
                    onSearchDeepCatalog = viewModel::searchDeepCatalogMusicBrainz,
                    noticeActions = CatalogNoticeActions(
                        onTryAgain = viewModel::askCatalogAgain,
                        onMusicBrainz = viewModel::askMusicBrainzInstead,
                        onDefault = viewModel::askUsualCatalog,
                        onChooseSource = viewModel::openDirectSearch,
                        onSettings = { viewModel.setShowSettingsSheet(true) },
                        onShowAll = { viewModel.setSearchFilter(SearchFilter.ALL) },
                    ),
                    onOpenMix = viewModel::openMixDetail,
                    onPlayMix = viewModel::playContextualMix,
                )

                AppTab.LIBRARY -> LibraryScreen(
                    state = state,
                    artAuthority = viewModel.artAuthority,
                    bottomContentPadding = contentPadding,
                    onToggleOfflineOnly = viewModel::toggleOfflineOnly,
                    onSelectCategory = viewModel::setLibraryCategory,
                    onOpenPlaylist = viewModel::openPlaylistDetail,
                    onOpenAlbum = viewModel::openAlbumDetail,
                    onOpenArtist = viewModel::openArtistDetail,
                    onTogglePin = viewModel::togglePin,
                    onPlayQueue = { tracks, startIndex, sourceLabel ->
                        viewModel.playQueue(tracks, startIndex, sourceLabel)
                    },
                    onPlayTriageCard = viewModel::playTriageFrom,
                    onStarTrack = { track -> viewModel.toggleStarTrack(track.id, track.starred) },
                    onRemoveTrack = { track ->
                        viewModel.requestLibraryTrackRemoval(track.id, track.title, track.artistName)
                    },
                    onAddToPlaylist = viewModel::openAddToPlaylist,
                    onShareTrack = viewModel::openShareTrack,
                    onPlayNextTrack = viewModel::enqueueTrackNext,
                    onAddTrackToQueue = viewModel::enqueueTrackLast,
                    onStartTrackRadio = viewModel::startTrackRadioForTrack,
                    onSoundProfileTrack = viewModel::openTrackSoundProfile,
                    onGoToTrackAlbum = viewModel::openAlbumForTrack,
                    onGoToTrackArtist = viewModel::openArtistForTrack,
                    onCreatePlaylist = { name, comment -> viewModel.createPlaylist(name, comment) },
                    onImportPlaylist = viewModel::openPlaylistImport,
                    onKeepDiscovery = { disc ->
                        val songId = disc.songId ?: return@LibraryScreen
                        viewModel.keepDiscoveryTrack(songId, disc.id, disc.title)
                    },
                    onDropDiscovery = { disc ->
                        val songId = disc.songId ?: return@LibraryScreen
                        viewModel.dropDiscoveryTrackWithUndo(songId, disc.title, disc.id)
                    },
                    onLibraryTrackQueryChange = viewModel.libraryTracks::type,
                    onSelectLibraryTrackSort = viewModel.libraryTracks::sortBy,
                    onToggleLibraryTrackSortOrder = viewModel.libraryTracks::reverse,
                    onLoadMoreLibraryTracks = viewModel.libraryTracks::loadMore,
                    onRetryLibraryTracks = viewModel.libraryTracks::retry,
                    onPlayAllLibraryTracks = { viewModel.libraryTracks.play(LibraryTracksQueue.PLAY_ALL) },
                    onPlayShuffledLibraryTracks = { viewModel.libraryTracks.play(LibraryTracksQueue.SHUFFLE) },
                    onSubmitLibraryTrackQuery = viewModel.libraryTracks::submit,
                    onPlayLibraryTrack = viewModel::playLibraryTrack,
                    onPlayAllStarredTracks = viewModel::playAllStarredTracks,
                    onPlayShuffledStarredTracks = viewModel::playShuffledStarredTracks,
                    onOpenMix = viewModel::openMixDetail,
                    onTriggerSync = {
                        viewModel.triggerManualSync(
                            aboveTracks = viewModel.uiState.value.libraryCategory == LibraryCategory.TRACKS,
                        )
                    },
                )
            }
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
                // The message stands above, so that it never covers or moves what can be taken back.
                Column(
                    modifier = Modifier
                        .undoNoticePlace(contentPadding)
                        .padding(bottom = if (isDirect) directBar else 0.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    pickNotice?.takeIf { !hasOpenOverlay }?.let { notice ->
                        PickNoticeCard(notice, viewTransfers, viewModel.sourcePicks::dismissNotice)
                    }
                    UndoNoticeBar(
                        notice = state.undoNotice.takeUnless { state.showNowPlayingSheet },
                        onUndo = viewModel::undo,
                    )
                }
            }
        }
    }

    // --- Overlays & Bottom Sheets ---
    if (state.showNowPlayingSheet) {
        NowPlayingSheet(
            state = state,
            playbackPositionMs = viewModel.playbackPositionMs,
            artAuthority = viewModel.artAuthority,
            onDismiss = { viewModel.setShowNowPlayingSheet(false) },
            onTogglePlayPause = viewModel::togglePlayPause,
            onRecover = viewModel::recoverPlayback,
            onSkipNext = viewModel::skipNext,
            onSkipPrevious = viewModel::skipPrevious,
            onSeekTo = viewModel::seekTo,
            onToggleShuffle = viewModel::toggleShuffle,
            onCycleRepeat = viewModel::cycleRepeatMode,
            onKeepDiscovery = {
                val pb = state.effectivePlayback
                val id = pb.currentTrackId ?: return@NowPlayingSheet
                viewModel.keepDiscoveryTrack(id, state.effectiveDiscoveryInfo?.id, pb.title)
            },
            onDropDiscovery = {
                val pb = state.effectivePlayback
                val id = pb.currentTrackId ?: return@NowPlayingSheet
                viewModel.dropDiscoveryTrackWithUndo(
                    trackId = id,
                    title = pb.title,
                    discoveryTrackId = state.effectiveDiscoveryInfo?.id,
                )
            },
            onStarToggle = {
                val pb = state.effectivePlayback
                val id = pb.currentTrackId ?: return@NowPlayingSheet
                viewModel.toggleStarTrack(id, pb.isStarred, state.effectiveDiscoveryInfo?.id)
            },
            onRate = { rating ->
                val id = state.effectivePlayback.currentTrackId ?: return@NowPlayingSheet
                viewModel.rateTrack(id, rating, state.effectiveDiscoveryInfo?.id)
            },
            onRequestLibraryRemoval = {
                val pb = state.effectivePlayback
                val id = pb.currentTrackId ?: return@NowPlayingSheet
                viewModel.requestLibraryTrackRemoval(id, pb.title, pb.artist)
            },
            onAddToPlaylist = {
                val pb = state.effectivePlayback
                val track = state.effectiveTrackDetails
                    ?: state.effectiveQueueTracks.getOrNull(pb.currentIndex)
                if (track != null) {
                    viewModel.openAddToPlaylist(track)
                } else {
                    viewModel.showMessage(context.getString(R.string.android_app_metadata_loading))
                }
            },
            onShareTrack = {
                val pb = state.effectivePlayback
                val track = state.effectiveTrackDetails
                    ?: state.effectiveQueueTracks.getOrNull(pb.currentIndex)
                if (track != null) {
                    viewModel.openShareTrack(track)
                } else {
                    viewModel.showMessage(context.getString(R.string.android_app_metadata_loading))
                }
            },
            onStartRadio = viewModel::startTrackRadio,
            onClickPlayingFrom = viewModel::navigateFromNowPlayingSource,
            onClickTitleOrAlbum = viewModel::navigateFromNowPlayingAlbum,
            onClickArtist = viewModel::navigateFromNowPlayingArtist,
            onToggleLyrics = { viewModel.setShowLyricsPanel(!state.showLyricsPanel) },
            onFetchLyrics = viewModel::fetchCurrentTrackLyrics,
            onOpenQueue = { viewModel.setShowQueueSheet(true) },
            onDismissQueue = { viewModel.setShowQueueSheet(false) },
            queueActions = remember(viewModel) {
                QueueActions(
                    onPlay = { index ->
                        viewModel.playQueueIndex(index)
                        viewModel.setShowQueueSheet(false)
                    },
                    onRemove = viewModel::removeQueueItemAt,
                    onMove = viewModel::moveQueueItem,
                    onPromote = viewModel::promoteEndlessItem,
                    onClearUpNext = viewModel::clearUpNext,
                    onUndo = viewModel::undo,
                    onOpenSave = viewModel::startSavingQueue,
                    onSave = viewModel::saveQueue,
                    onCloseSave = viewModel::closeSaveQueue,
                    onSetEndless = viewModel::setEndlessEnabled,
                    onSetEndlessFeel = viewModel::setEndlessFeel,
                    onRefreshEndless = viewModel::refreshEndlessQueue,
                )
            },
            onOpenConnect = { viewModel.setShowConnectSheet(true) },
            onClaimActiveDevice = viewModel::claimActiveConnectDevice,
            onSetRemoteVolume = viewModel::setRemoteVolume,
            onToggleRemoteMute = viewModel::toggleRemoteMute,
            onDismissNotice = viewModel::dismissNotice,
            onSelectSleepTimerMinutes = viewModel::setSleepTimerMinutes,
            onSelectSleepTimerEndOfTrack = viewModel::setSleepTimerEndOfTrack,
            onExtendSleepTimerMinutes = viewModel::extendSleepTimerMinutes,
            onCancelSleepTimer = viewModel::cancelSleepTimer,
            onOpenTrackSoundProfile = viewModel::openCurrentNowPlayingSoundProfile,
        )
    }

    if (state.showConnectSheet) {
        ConnectDevicesSheet(
            state = state,
            onDismiss = { viewModel.setShowConnectSheet(false) },
            onReconnect = { viewModel.reconnectConnect(force = true) },
            onControlRemote = viewModel::selectRemoteDeviceToControl,
            onUseLocal = viewModel::switchToLocalControl,
            onClaimActive = viewModel::claimActiveConnectDevice,
            onTransferTo = viewModel::transferPlaybackToDevice,
            onRenameDevice = viewModel::renameConnectDevice,
            onDismissNotice = viewModel::dismissNotice,
        )
    }

    if (state.showSettingsSheet) {
        val history by viewModel.discoveryHistory.collectAsStateWithLifecycle()
        SettingsSheet(
            state = state,
            onDismiss = { viewModel.setShowSettingsSheet(false) },
            onToggleOled = viewModel::toggleOledMode,
            onSelectLocale = viewModel::setLocalePreference,
            onSelectAutoSecondaryAction = viewModel::setLibrarySecondaryAction,
            onSelectQualityProfile = viewModel::setAudioQualityProfile,
            onSelectReplayGainMode = viewModel::setReplayGainMode,
            onChangeReplayGainPreampDb = viewModel::setReplayGainPreampDb,
            onToggleEndlessEnabled = viewModel::setEndlessEnabledInSettings,
            onSelectEndlessFeel = viewModel::setEndlessFeel,
            onChangeEndlessBatchSize = viewModel::setEndlessBatchSize,
            onChangeEndlessTriggerRemaining = viewModel::setEndlessTriggerRemaining,
            onToggleEndlessIncludeDiscovery = viewModel::setEndlessIncludeDiscovery,
            onRetryEndless = viewModel::retryEndlessSettings,
            onResolveEndless = viewModel::resolveEndlessSettings,
            onResetEndlessTiming = viewModel::resetEndlessTiming,
            history = history,
            onChangeHistory = viewModel::setDiscoveryHistory,
            onRetryHistory = viewModel::refreshDiscoveryHistory,
            discoveryMixSettings = { DiscoveryMixSettings(viewModel, state.config.offlineOnly) },
            onOpenTasteAndWeather = {
                viewModel.setShowSettingsSheet(false)
                viewModel.setShowCultureEditor(true)
                viewModel.selectTab(AppTab.DISCOVER)
            },
            onSelectCacheQuota = viewModel::setCacheMaxAudioBytes,
            onSelectDownloadFolder = viewModel::setDownloadFolder,
            onClearUnpinnedCache = viewModel::clearUnpinnedCache,
            onToggleAutoPinDriveMix = viewModel::setAutoPinDriveMix,
            onToggleAutoPinStarred = viewModel::setAutoPinStarred,
            onToggleAutoPinWeeklyRadar = viewModel::setAutoPinWeeklyRadar,
            onToggleAutoPinActiveSeasonal = viewModel::setAutoPinActiveSeasonal,
            onToggleWifiOnlyAutoCache = viewModel::setWifiOnlyAutoCache,
            onToggleAcceptShares = viewModel::setAcceptShares,
            onRetryAcceptShares = viewModel::loadAcceptShares,
            onOpenShareHistory = viewModel::openShareHistory,
            onToggleShareNotifications = viewModel::setShareNotificationsEnabled,
            onOpenChangePassword = viewModel::openChangePasswordDialog,
            onOpenLinkDevice = viewModel::openLinkDevice,
            onDismissChangePassword = viewModel::dismissChangePasswordDialog,
            onSubmitChangePassword = viewModel::submitChangePassword,
            onTriggerSync = { viewModel.triggerManualSync() },
            onDrainOutbox = viewModel::drainOutboxNow,
            onRetryFailedOutbox = viewModel::retryFailedOutbox,
            onSignOut = viewModel::disconnectSession,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
        )
    }

    val linkDevice by viewModel.linkDeviceState.collectAsStateWithLifecycle()
    linkDevice?.let { link ->
        LinkDeviceSheet(
            state = link,
            onClose = viewModel::closeLinkDevice,
            onAgain = viewModel::linkDeviceAgain,
            onDone = viewModel::finishLinkDevice,
            onCheck = viewModel::checkLinkCodeAgain,
        )
    }

    state.selectedMixDetail?.let { mixDetail ->
        MixDetailSheet(
            detail = mixDetail,
            state = state,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            artAuthority = viewModel.artAuthority,
            onDismiss = viewModel::closeMixDetail,
            onPlayAll = {
                if (mixDetail.tracks.isNotEmpty()) {
                    viewModel.playQueue(
                        tracks = mixDetail.tracks,
                        startIndex = 0,
                        sourceLabel = mixDetail.mix.title,
                        origin = PlaybackOrigin.Mix(
                            slug = mixDetail.mix.slug,
                            playlistId = mixDetail.mix.navidromePlaylistId,
                        ),
                    )
                } else {
                    viewModel.playContextualMix(mixDetail.mix)
                }
            },
            onShuffle = { viewModel.playMixShuffled(mixDetail.mix, mixDetail.tracks) },
            onPlayIndex = { idx ->
                viewModel.playQueue(
                    tracks = mixDetail.tracks,
                    startIndex = idx,
                    sourceLabel = mixDetail.mix.title,
                    origin = PlaybackOrigin.Mix(
                        slug = mixDetail.mix.slug,
                        playlistId = mixDetail.mix.navidromePlaylistId,
                    ),
                )
            },
            onSteer = { option -> viewModel.steerSeasonalPack(mixDetail.mix.slug, option) },
            onTogglePin = viewModel::togglePin,
            onKeepOffline = viewModel::keepOffline,
            onRefreshMix = { viewModel.refreshMix(mixDetail.mix.slug) },
            onSaveAsPlaylist = { name, comment ->
                viewModel.createPlaylist(name, comment, mixDetail.tracks.map { it.id })
            },
            onStarTrack = { track -> viewModel.toggleStarTrack(track.id, track.starred) },
            onAddToPlaylist = viewModel::openAddToPlaylist,
            onShareTrack = viewModel::openShareTrack,
            onPlayNextTrack = viewModel::enqueueTrackNext,
            onAddTrackToQueue = viewModel::enqueueTrackLast,
            onStartTrackRadio = viewModel::startTrackRadioForTrack,
            onSoundProfileTrack = viewModel::openTrackSoundProfile,
            onGoToTrackAlbum = viewModel::openAlbumForTrack,
            onGoToTrackArtist = viewModel::openArtistForTrack,
        )
    }

    state.selectedContainer?.let { detail ->
        val copyName = stringResource(R.string.library_copy_suffix, detail.title)
        ContainerDetailSheet(
            detail = detail,
            state = state,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            playlistMutationInFlight = state.playlistMutationInFlight,
            deletingPlaylistId = state.deletingPlaylistId,
            artAuthority = viewModel.artAuthority,
            onDismiss = viewModel::closeContainerDetail,
            onPlayAll = {
                val isPlaylist = detail.kind == ContainerKind.USER_PLAYLIST ||
                    detail.kind == ContainerKind.SMART_PLAYLIST
                val origin = if (isPlaylist) {
                    PlaybackOrigin.Playlist(
                        playlistId = detail.id,
                        sleeveSlug = resolvePlaylistSleeveSlug(detail.title, detail.slug, detail.playlistKind),
                    )
                } else {
                    PlaybackOrigin.NonMix
                }
                viewModel.playQueue(
                    tracks = detail.tracks,
                    startIndex = 0,
                    sourceLabel = detail.title,
                    origin = origin,
                    isAlbumContext = detail.kind == ContainerKind.ALBUM,
                )
            },
            onShuffleAll = {
                if (detail.tracks.isNotEmpty()) {
                    val isPlaylist = detail.kind == ContainerKind.USER_PLAYLIST ||
                        detail.kind == ContainerKind.SMART_PLAYLIST
                    val origin = if (isPlaylist) {
                        PlaybackOrigin.Playlist(
                            playlistId = detail.id,
                            sleeveSlug = resolvePlaylistSleeveSlug(detail.title, detail.slug, detail.playlistKind),
                        )
                    } else {
                        PlaybackOrigin.NonMix
                    }
                    viewModel.playQueue(
                        tracks = detail.tracks,
                        startIndex = detail.tracks.indices.random(),
                        sourceLabel = detail.title,
                        origin = origin,
                        shuffle = true,
                        isAlbumContext = false,
                    )
                }
            },
            onPlayIndex = { idx ->
                val isPlaylist = detail.kind == ContainerKind.USER_PLAYLIST ||
                    detail.kind == ContainerKind.SMART_PLAYLIST
                val origin = if (isPlaylist) {
                    PlaybackOrigin.Playlist(
                        playlistId = detail.id,
                        sleeveSlug = resolvePlaylistSleeveSlug(detail.title, detail.slug, detail.playlistKind),
                    )
                } else {
                    PlaybackOrigin.NonMix
                }
                viewModel.playQueue(
                    tracks = detail.tracks,
                    startIndex = idx,
                    sourceLabel = detail.title,
                    origin = origin,
                    isAlbumContext = detail.kind == ContainerKind.ALBUM,
                )
            },
            onPlayTrackInDetail = { track ->
                val targetIndex = detail.tracks.indexOfFirst { it.id == track.id }.coerceAtLeast(0)
                viewModel.playQueue(
                    tracks = detail.tracks,
                    startIndex = targetIndex,
                    sourceLabel = detail.title,
                    origin = PlaybackOrigin.NonMix,
                    isAlbumContext = false,
                )
            },
            onOpenAlbum = viewModel::openAlbumDetail,
            onTogglePin = {
                detail.pinTarget?.let { target -> viewModel.togglePin(target, detail.title) }
            },
            onKeepOffline = {
                detail.pinTarget?.let { target -> viewModel.keepOffline(target, detail.title) }
            },
            onAddAllToQueue = { viewModel.enqueueTracksLast(detail.tracks, sourceLabel = detail.title) },
            onAddAllToPlaylist = {
                viewModel.addSongsToPlaylist(detail.title, detail.artist, detail.tracks.map { it.id })
            },
            onOpenEditions = { viewModel.openAlbumEditions(detail.id, detail.title, detail.artist) },
            onDuplicatePlaylist = {
                viewModel.createPlaylist(copyName, detail.comment, detail.tracks.map { it.id })
            },
            onStarTrack = { track -> viewModel.toggleStarTrack(track.id, track.starred) },
            onAddToPlaylist = viewModel::openAddToPlaylist,
            onShareTrack = viewModel::openShareTrack,
            onPlayNextTrack = viewModel::enqueueTrackNext,
            onAddTrackToQueue = viewModel::enqueueTrackLast,
            onStartTrackRadio = viewModel::startTrackRadioForTrack,
            onSoundProfileTrack = viewModel::openTrackSoundProfile,
            onGoToTrackAlbum = viewModel::openAlbumForTrack,
            onGoToTrackArtist = viewModel::openArtistForTrack,
            onShareAlbum = viewModel::openShareAlbum,
            onRemoveFromPlaylist = { track ->
                viewModel.removeTrackFromPlaylist(detail.id, track)
            },
            onRemoveFromLibrary = { track ->
                viewModel.requestLibraryTrackRemoval(track.id, track.title, track.artistName)
            },
            onRenamePlaylist = { name, comment ->
                viewModel.updatePlaylist(detail.id, name, comment)
            },
            onDeletePlaylist = {
                viewModel.deletePlaylist(detail.id, detail.title)
            },
            onDeleteAlbum = {
                viewModel.requestAlbumDeletion(detail.id, detail.title, detail.artist)
            },
        )
    }

    vibeStudioState.soundSheetSeed?.let { seed ->
        TrackSoundSheet(
            seed = seed,
            profile = vibeStudioState.soundProfile,
            isLoading = vibeStudioState.soundProfileLoading,
            isOfflineFallback = vibeStudioState.soundProfileOfflineFallback,
            errorMessage = vibeStudioState.soundProfileError,
            offlineTrackIds = state.offlineTrackIds,
            isOfflineOnly = state.config.offlineOnly,
            artAuthority = viewModel.artAuthority,
            onDismiss = viewModel::dismissTrackSoundSheet,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            onDriftFromSeed = viewModel::driftFromTrackSound,
            onPlaySimilarTrack = viewModel::playSimilarTrack,
            onPlaySimilarNext = viewModel::playSimilarTrackNext,
            onDriftFromSimilarTrack = viewModel::driftFromSimilarTrack,
        )
    }

    val noticeInSheet = @Composable {
        PickNoticePopup(pickNotice, viewTransfers, viewModel.sourcePicks::dismissNotice)
    }
    val remoteAlbum = state.remoteAlbumDetail
    val remoteArtist = state.remoteArtistDetail
    val remoteSong = state.remoteSongDetail
    if (remoteSong != null) {
        RemoteSongSheet(
            song = remoteSong,
            state = state,
            actions = catalogActions,
            onDismiss = viewModel::closeRemoteTrack,
            onDismissNotice = viewModel::dismissNotice,
            pickNotice = noticeInSheet,
        )
    } else if (remoteAlbum != null) {
        RemoteAlbumDetailSheet(
            detail = remoteAlbum,
            state = state,
            actions = catalogActions,
            onDismiss = viewModel::closeRemoteAlbum,
            onRetry = viewModel::retryRemoteAlbum,
            onSettings = {
                viewModel.closeRemoteAlbum()
                viewModel.setShowSettingsSheet(true)
            },
            onDismissNotice = viewModel::dismissNotice,
            onBackToArtist = if (remoteAlbum.returnToArtist != null) viewModel::closeRemoteAlbum else null,
            pickNotice = noticeInSheet,
        )
    } else if (remoteArtist != null) {
        RemoteArtistDetailSheet(
            detail = remoteArtist,
            state = state,
            actions = catalogActions,
            onDismiss = viewModel::closeRemoteArtist,
            onRetry = viewModel::retryRemoteArtist,
            onSettings = {
                viewModel.closeRemoteArtist()
                viewModel.setShowSettingsSheet(true)
            },
            onDismissNotice = viewModel::dismissNotice,
            pickNotice = noticeInSheet,
        )
    }

    sourcePick?.let { shown ->
        DownloadOptionsSheet(
            shown = shown,
            isLive = state.transferSnapshot?.connected == true,
            offlineOnly = state.config.offlineOnly,
            onViewTransfers = viewTransfers,
            onDismiss = viewModel.sourcePicks::hide,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            isAdmin = state.isAdmin,
        )
    }

    // After the page it was opened from, so that it is still in front once the phone was turned.
    if (state.showTransfersSheet) {
        TransfersSheet(
            state = state,
            onDismiss = { viewModel.setShowTransfersSheet(false) },
            onStopTransfers = viewModel::stopTransfers,
            onClearHistory = viewModel::clearTransferHistory,
            onDismissTransfers = viewModel::dismissTransfers,
            onReviewDiscard = viewModel::reviewDiscard,
            onCheckDiscardAgain = viewModel::checkDiscardAgain,
            onConfirmDiscard = viewModel::confirmDiscard,
            onCloseDiscardReview = viewModel::closeDiscardReview,
            onFindMatches = viewModel::findTransferMatches,
            onCloseMatchPicker = viewModel::closeMatchPicker,
            onResolveImportChoice = viewModel::resolveImportChoice,
            onReconnect = viewModel::reconnectTransfers,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
        )
    }

    state.songRemoval?.let { removal ->
        MultiListenerGuardSheet(
            removal = removal,
            onDismiss = viewModel::dismissGuardSheet,
            onConfirm = { removal.preview?.let(viewModel::confirmGuardedRemoval) },
        )
    }

    state.albumEditions?.let { album ->
        AlbumEditionsSheet(
            album = album,
            onDismiss = viewModel::dismissAlbumEditions,
            onPick = viewModel::openAlbumEdition,
            onRetry = { viewModel.openAlbumEditions(album.albumId, album.title, album.artist) },
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
        )
    }

    state.albumDeletion?.let { deletion ->
        AlbumDeleteGuardSheet(
            deletion = deletion,
            busy = state.albumDeleteInFlight,
            onDismiss = viewModel::dismissAlbumGuardSheet,
            onConfirm = { deletion.preview?.let(viewModel::confirmAlbumDeletion) },
        )
    }

    state.shareSheet?.let { shareState ->
        ShareBottomSheet(
            shareState = shareState,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            onDismiss = viewModel::closeShareSheet,
            onRetryLoadRecipients = viewModel::retryLoadShareRecipients,
            onToggleRecipient = viewModel::toggleShareRecipient,
            onSelectAllRecipients = viewModel::selectAllShareRecipients,
            onClearRecipients = viewModel::clearShareRecipients,
            onSubmitShare = viewModel::submitShare,
        )
    }

    if (state.shareHistory.isOpen) {
        ShareHistorySheet(
            historyState = state.shareHistory,
            currentUsername = state.config.username,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            onDismiss = viewModel::closeShareHistory,
            onSelectDirection = viewModel::setShareHistoryDirection,
            onRefresh = viewModel::refreshShareHistory,
            onOpenEntry = viewModel::openSharedBatchFromHistory,
            onGoOnline = { if (state.config.offlineOnly) viewModel.toggleOfflineOnly() },
        )
    }

    if (state.notificationsInbox.isOpen) {
        NotificationsInboxSheet(
            inboxState = state.notificationsInbox,
            unreadCount = state.unreadNotificationCount,
            artAuthority = viewModel.artAuthority,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            onDismiss = viewModel::closeNotificationsInbox,
            onRefresh = { viewModel.refreshNotifications(forceList = true) },
            onMarkAllRead = viewModel::markAllNotificationsRead,
            onOpenNotification = viewModel::openNotification,
            onDismissNotification = viewModel::dismissNotification,
        )
    }

    if (state.sharedBatch.isOpen) {
        SharedBatchSheet(
            sharedState = state.sharedBatch,
            artAuthority = viewModel.artAuthority,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            onDismiss = viewModel::closeSharedBatch,
            onRefresh = viewModel::refreshSharedBatch,
            onPlayAll = viewModel::playSharedBatch,
            onPlayNextAll = viewModel::enqueueSharedBatchNext,
            onAddAllToQueue = viewModel::enqueueSharedBatchLast,
            onOpenAlbum = viewModel::openSharedBatchAlbum,
            onPlayTrack = viewModel::playSharedBatchTrack,
            onPlayTrackNext = viewModel::enqueueSharedBatchTrackNext,
            onAddTrackToQueue = viewModel::enqueueSharedBatchTrackLast,
            onAddToPlaylist = viewModel::openSharedTrackPlaylistPicker,
        )
    }

    state.addToPlaylist?.let { songs ->
        AddToPlaylistSheet(
            songs = songs,
            playlists = state.editableUserPlaylists,
            artAuthority = viewModel.artAuthority,
            isBusy = state.playlistMutationInFlight,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            onDismiss = viewModel::dismissAddToPlaylist,
            onSelectPlaylist = { playlist -> viewModel.addToPlaylist(playlist, songs) },
            onCreatePlaylistWithTrack = { name, comment ->
                viewModel.createPlaylist(name, comment, songs.songIds)
            },
        )
    }

    if (!hasOpenOverlay && state.foregroundShareBanner == null) {
        FloatingNotice(state.notice, viewModel::dismissNotice)
    }

    state.foregroundShareBanner?.let { banner ->
        Popup(
            alignment = Alignment.TopCenter,
            properties = PopupProperties(
                focusable = false,
                dismissOnBackPress = false,
                dismissOnClickOutside = false,
                clippingEnabled = false,
            ),
        ) {
            ForegroundShareBannerCard(
                banner = banner,
                onOpen = viewModel::onClickForegroundShareBanner,
                onDismiss = viewModel::dismissForegroundShareBanner,
            )
        }
    }
}

internal fun AppTab.labelRes(): Int = when (this) {
    AppTab.HOME -> R.string.android_nav_home
    AppTab.DISCOVER -> R.string.android_nav_discover
    AppTab.SEARCH -> R.string.android_nav_search
    AppTab.LIBRARY -> R.string.android_nav_library
}

@Composable
internal fun SoulbeetTopAppBar(
    title: String,
    offlineOnly: Boolean,
    unreadNotifications: Int,
    activeTransfers: Int,
    needsAttentionTransfers: Int,
    showConnectAction: Boolean,
    isRemoteControlling: Boolean,
    onOpenConnect: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenTransfers: () -> Unit,
    onToggleOffline: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.canvas)
            .statusBarsPadding(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
                .height(56.dp)
                .padding(start = 12.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Row(
                modifier = Modifier.weight(1f),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                SoulbeetPixelLogo(size = 26.dp)
                Text(
                    text = title,
                    style = type.titleMd,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(0.dp),
            ) {
                if (showConnectAction) {
                    IconButton(
                        onClick = onOpenConnect,
                        modifier = Modifier.size(44.dp),
                    ) {
                        Icon(
                            imageVector = if (isRemoteControlling) Icons.Filled.CastConnected else Icons.Filled.Cast,
                            contentDescription = stringResource(R.string.android_topbar_connect_cd),
                            tint = if (isRemoteControlling) colors.leafText else colors.textSecondary,
                        )
                    }
                }

                // Notification Bell button with unread badge (9+ cap)
                val hasUnread = unreadNotifications > 0
                val notifBadgeText = if (unreadNotifications > 9) "9+" else "$unreadNotifications"
                val notifDescription = if (hasUnread) {
                    stringResource(R.string.android_topbar_notifications_unread_cd, unreadNotifications)
                } else {
                    stringResource(R.string.android_topbar_notifications_cd)
                }
                IconButton(
                    onClick = onOpenNotifications,
                    modifier = Modifier.size(44.dp),
                ) {
                    Box(modifier = Modifier.fillMaxSize()) {
                        Icon(
                            imageVector = if (hasUnread) {
                                Icons.Rounded.Notifications
                            } else {
                                Icons.Rounded.NotificationsNone
                            },
                            contentDescription = notifDescription,
                            tint = if (hasUnread) colors.leafText else colors.textSecondary,
                            modifier = Modifier.align(Alignment.Center),
                        )
                        if (hasUnread) {
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier
                                    .align(Alignment.TopEnd)
                                    .padding(top = 5.dp, end = 3.dp)
                                    .heightIn(min = 16.dp)
                                    .widthIn(min = 16.dp)
                                    .clip(SoulbeetShapes.full)
                                    .background(colors.leafSolid)
                                    .border(1.dp, colors.canvas, SoulbeetShapes.full)
                                    .padding(horizontal = 4.dp, vertical = 1.dp)
                                    .clearAndSetSemantics {},
                            ) {
                                Text(
                                    text = notifBadgeText,
                                    style = type.monoXs.copy(fontSize = 9.sp, lineHeight = 11.sp),
                                    color = colors.leafInk,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                }

                val hasAttention = needsAttentionTransfers > 0
                val hasActive = activeTransfers > 0
                val showBadge = hasAttention || hasActive
                val badgeCount = if (hasAttention) needsAttentionTransfers else activeTransfers
                val badgeText = when {
                    badgeCount > 99 -> "99+"
                    hasAttention -> "$badgeCount!"
                    else -> "$badgeCount"
                }
                val iconTint = when {
                    hasAttention -> colors.gold
                    hasActive -> colors.accentText
                    else -> colors.textSecondary
                }
                val transferDescription = when {
                    hasAttention && hasActive ->
                        stringResource(
                            R.string.android_app_transfers_both_cd,
                            activeTransfers.toString(),
                            needsAttentionTransfers.toString(),
                        )
                    hasAttention ->
                        stringResource(
                            R.string.android_app_transfers_attention_cd,
                            needsAttentionTransfers.toString(),
                        )
                    hasActive ->
                        stringResource(
                            R.string.android_app_transfers_active_cd,
                            activeTransfers.toString(),
                        )
                    else ->
                        stringResource(R.string.android_topbar_transfers_cd)
                }
                IconButton(
                    onClick = onOpenTransfers,
                    modifier = Modifier.size(44.dp),
                ) {
                    Box(modifier = Modifier.fillMaxSize()) {
                        Icon(
                            imageVector = Icons.Filled.CloudDownload,
                            contentDescription = transferDescription,
                            tint = iconTint,
                            modifier = Modifier.align(Alignment.Center),
                        )
                        if (showBadge) {
                            val badgeBg = if (hasAttention) colors.gold else colors.accentText
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier
                                    .align(Alignment.TopEnd)
                                    .padding(top = 5.dp, end = 3.dp)
                                    .heightIn(min = 16.dp)
                                    .widthIn(min = 16.dp)
                                    .clip(SoulbeetShapes.full)
                                    .background(badgeBg)
                                    .border(1.dp, colors.canvas, SoulbeetShapes.full)
                                    .padding(horizontal = 4.dp, vertical = 1.dp)
                                    .clearAndSetSemantics {},
                            ) {
                                Text(
                                    text = badgeText,
                                    style = type.monoXs.copy(fontSize = 9.sp, lineHeight = 11.sp),
                                    color = colors.leafInk,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                }

                // Compact Online status indicator (expands to "Offline" pill when Offline Only is active)
                val offlineGold = colors.gold
                val offlineGoldSurface = colors.goldSurface
                val offlineGoldBorder = colors.gold.copy(alpha = 0.45f)
                val statusDescription = if (offlineOnly) {
                    stringResource(R.string.android_topbar_offline_active_cd)
                } else {
                    stringResource(R.string.android_topbar_online_cd)
                }
                Box(
                    modifier = Modifier
                        .heightIn(min = 44.dp)
                        .widthIn(min = 44.dp)
                        .clip(SoulbeetShapes.full)
                        .semantics { contentDescription = statusDescription }
                        .clickable(role = Role.Button, onClick = onToggleOffline),
                    contentAlignment = Alignment.Center,
                ) {
                    Surface(
                        modifier = Modifier.height(30.dp),
                        color = if (offlineOnly) offlineGoldSurface else colors.surface,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(
                            1.dp,
                            if (offlineOnly) offlineGoldBorder else colors.borderDefault,
                        ),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = if (offlineOnly) 9.dp else 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(5.dp),
                        ) {
                            if (offlineOnly) {
                                Icon(
                                    imageVector = Icons.Filled.CloudOff,
                                    contentDescription = null,
                                    tint = offlineGold,
                                    modifier = Modifier.size(14.dp),
                                )
                                Text(
                                    text = stringResource(R.string.android_topbar_offline),
                                    style = type.monoXs,
                                    color = offlineGold,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            } else {
                                Box(
                                    modifier = Modifier.size(14.dp),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Box(
                                        modifier = Modifier
                                            .size(8.dp)
                                            .clip(CircleShape)
                                            .background(colors.leafGlow),
                                    )
                                }
                            }
                        }
                    }
                }

                IconButton(
                    onClick = onOpenSettings,
                    modifier = Modifier.size(44.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Settings,
                        contentDescription = stringResource(R.string.android_topbar_settings_cd),
                        tint = colors.textSecondary,
                    )
                }
            }
        }
        HorizontalDivider(color = colors.borderSubtle)
    }
}

internal const val MiniPlayerHighlightAlpha = 0.13f

@Composable
private fun Modifier.playerHighlight(alpha: Float, verticalInset: Dp): Modifier {
    val opacity = animateFloatAsState(alpha, tween(90), label = "Mini-player highlight")
    return drawBehind {
        if (opacity.value > 0f) {
            val inset = verticalInset.toPx()
            drawRoundRect(
                color = Color.White.copy(alpha = opacity.value),
                topLeft = Offset(0f, -inset),
                size = Size(size.width, size.height + 2 * inset),
                cornerRadius = CornerRadius(14.dp.toPx()),
            )
        }
    }
}

@Composable
private fun Modifier.playerFeedback(
    target: MutableInteractionSource,
    rowActive: Boolean,
    verticalInset: Dp = 0.dp,
    padding: PaddingValues = PaddingValues(0.dp),
): Modifier {
    val pointer = remember { MutableInteractionSource() }
    val hovered by pointer.collectIsHoveredAsState()
    val pressed by target.collectIsPressedAsState()
    val focused by target.collectIsFocusedAsState()
    val opacity = when {
        rowActive -> 0f
        pressed -> 0.16f
        focused -> MiniPlayerHighlightAlpha
        hovered -> 0.085f
        else -> 0f
    }
    return playerHighlight(opacity, verticalInset).padding(padding).hoverable(pointer)
}

@Composable
private fun MiniPlayerButton(
    rowActive: Boolean,
    onClick: () -> Unit,
    enabled: Boolean = true,
    content: @Composable () -> Unit,
) {
    val action = remember { MutableInteractionSource() }
    Box(
        modifier = Modifier
            // 48 dp to touch in a row 44 high: the rest reaches into the space above it.
            .layout { measurable, constraints ->
                val button = measurable.measure(constraints)
                val reach = 4.dp.roundToPx()
                layout(button.width, button.height - reach) { button.place(0, -reach) }
            }
            .size(48.dp)
            .clickable(
                interactionSource = action,
                indication = null,
                enabled = enabled,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(start = 4.dp, end = 4.dp, top = 6.dp, bottom = 2.dp)
            .playerFeedback(action, rowActive),
        contentAlignment = Alignment.Center,
    ) {
        content()
    }
}

private val MiniPlayerSecondary = Color(0xFFEDE6F5)

@Composable
internal fun MiniPlayer(
    state: AppUiState,
    playbackPositionMs: StateFlow<Long>,
    artAuthority: String,
    onExpand: () -> Unit,
    onOpenConnect: () -> Unit,
    onTogglePlayPause: () -> Unit,
    onRecover: (FailureAction) -> Unit,
    onSeekTo: (Long) -> Unit,
    onSkipNext: () -> Unit,
    onSkipPrevious: () -> Unit,
    onContextAction: () -> Unit,
    modifier: Modifier = Modifier,
    onArtworkTint: ((Color) -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val haptics = LocalHapticFeedback.current
    val pb = state.effectivePlayback
    val controlledDevice = state.controlledDevice
    val isRemote = controlledDevice != null
    val idle = isRemote && pb.currentTrackId == null
    val notice = pb.notice.takeUnless { idle }
    val hasConnectOnline = !state.config.offlineOnly && state.connectState?.connected == true
    val hasSiblingDevices = (state.connectState?.devices?.count { it.deviceId != state.config.deviceId } ?: 0) > 0

    var playerHeightPx by remember { mutableIntStateOf(0) }

    BoxWithConstraints(modifier.fillMaxWidth().padding(horizontal = 12.dp).testTag("MiniPlayerCard")) {
        val showConnect = !state.config.offlineOnly && maxWidth > 300.dp &&
            !(notice.hidesSongTools && maxWidth < 336.dp)
        val compact = maxWidth <= 276.dp
        val trackPadding = if (maxHeight < 480.dp) 6.dp else 8.dp
        val topPadding = if (isRemote && maxHeight >= 480.dp) 12.dp else 6.dp
        Column(Modifier.onSizeChanged { playerHeightPx = it.height }) {
            if (controlledDevice != null) {
                val devices = remember { MutableInteractionSource() }
                PlaybackDeviceLabel(
                    device = controlledDevice,
                    playing = pb.isPlaying,
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable(interactionSource = devices, indication = null, role = Role.Button, onClick = onOpenConnect)
                        .wrapContentWidth(Alignment.Start)
                        .playerFeedback(devices, rowActive = false)
                        .padding(horizontal = if (compact) 6.dp else 10.dp, vertical = 4.dp),
                )
            }

            val expand = remember { MutableInteractionSource() }
            val pressing by expand.collectIsPressedAsState()
            var swiping by remember(pb.currentTrackId, controlledDevice?.deviceId) { mutableStateOf(false) }
            val rowActive = pressing || swiping
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 50.dp)
                    .pointerInput(pb.currentTrackId, controlledDevice?.deviceId) {
                        var drag = Offset.Zero
                        detectDragGestures(
                            onDragStart = { drag = Offset.Zero },
                            onDragCancel = { swiping = false },
                            onDragEnd = {
                                swiping = false
                                when {
                                    drag.y < -80f && abs(drag.y) > abs(drag.x) -> onExpand()
                                    drag.x < -100f && abs(drag.x) > abs(drag.y) -> onSkipNext()
                                    drag.x > 100f && abs(drag.x) > abs(drag.y) -> onSkipPrevious()
                                }
                            },
                            onDrag = { _, amount ->
                                drag += amount
                                if (abs(drag.x) > abs(drag.y)) swiping = true
                            },
                        )
                    }
                    .clickable(interactionSource = expand, indication = null, role = Role.Button, onClick = onExpand)
                    .padding(start = 2.dp, end = 2.dp, top = topPadding)
                    .playerHighlight(if (rowActive) MiniPlayerHighlightAlpha else 0f, trackPadding)
                    .padding(end = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .padding(end = 2.dp)
                        .wrapContentWidth(Alignment.Start)
                        .playerFeedback(
                            target = expand,
                            rowActive = rowActive,
                            verticalInset = trackPadding,
                            padding = if (compact) PaddingValues(horizontal = 4.dp) else PaddingValues(start = 8.dp, end = 12.dp),
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (!idle || !compact) {
                        TrackArtwork(
                            coverArtId = pb.coverArtId,
                            artAuthority = artAuthority,
                            fallbackTitle = pb.title,
                            size = 44.dp,
                            modifier = Modifier.testTag("MiniPlayerArtwork"),
                            shape = SoulbeetShapes.xs,
                            onArtworkTint = onArtworkTint,
                        )
                        Spacer(modifier = Modifier.width(if (compact) 6.dp else 10.dp))
                    }

                    Column(
                        modifier = Modifier.weight(1f, fill = false),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        Text(
                            text = if (idle) {
                                stringResource(R.string.android_player_nothing_playing)
                            } else {
                                pb.title.ifBlank { stringResource(R.string.android_common_untitled_track) }
                            },
                            style = if (compact) type.bodySm else type.body,
                            color = colors.textPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        val artistStyle = if (compact) type.bodySm.copy(fontSize = 12.sp, lineHeight = 16.sp) else type.bodySm
                        PlaybackNoticeLine(
                            notice = notice,
                            // The row reads the title already.
                            song = "",
                            style = artistStyle,
                            waitingColor = MiniPlayerSecondary,
                            announce = !state.showNowPlayingSheet,
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Text(
                                    text = if (idle) {
                                        stringResource(R.string.android_player_pick_track)
                                    } else {
                                        pb.artist.ifBlank { stringResource(R.string.android_common_unknown_artist) }
                                    },
                                    style = artistStyle,
                                    color = MiniPlayerSecondary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f, fill = false),
                                )
                                if (pb.isPendingDiscovery) {
                                    val previewCd = stringResource(pb.previewHintResource())
                                    Surface(
                                        color = colors.accentSurface,
                                        shape = SoulbeetShapes.full,
                                        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.4f)),
                                        modifier = Modifier
                                            .widthIn(max = 108.dp)
                                            .semantics {
                                                contentDescription = previewCd
                                            },
                                    ) {
                                        Text(
                                            text = stringResource(R.string.android_player_preview).uppercase(),
                                            style = type.monoXs,
                                            color = colors.accentText,
                                            maxLines = 1,
                                            softWrap = false,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 1.dp),
                                        )
                                    }
                                }
                                if (pb.userRating > 0) {
                                    CompactStarBadge(rating = pb.userRating)
                                }
                            }
                        }
                    }
                }

                if (showConnect) {
                    MiniPlayerButton(
                        rowActive = rowActive,
                        onClick = onOpenConnect,
                    ) {
                        Icon(
                            imageVector = if (isRemote) Icons.Filled.CastConnected else Icons.Filled.Cast,
                            contentDescription = stringResource(R.string.android_topbar_connect_cd),
                            tint = when {
                                isRemote -> colors.leafText
                                hasConnectOnline && hasSiblingDevices -> colors.leafText.copy(alpha = 0.85f)
                                else -> MiniPlayerSecondary
                            },
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }

                if (pb.currentTrackId != null && !notice.hidesSongTools) {
                    key(pb.currentTrackId, controlledDevice?.deviceId, pb.isPendingDiscovery) {
                        MiniPlayerButton(
                            rowActive = rowActive,
                            onClick = {
                                haptics.performHapticFeedback(
                                    if (pb.isPendingDiscovery) HapticFeedbackType.LongPress else HapticFeedbackType.TextHandleMove,
                                )
                                onContextAction()
                            },
                        ) {
                            if (pb.isPendingDiscovery) {
                                Icon(
                                    imageVector = Icons.Filled.Check,
                                    contentDescription = stringResource(R.string.android_player_keep_discovery_cd),
                                    tint = colors.leafText,
                                )
                            } else {
                                Icon(
                                    imageVector = if (pb.isStarred) Icons.Filled.Favorite else Icons.Outlined.FavoriteBorder,
                                    contentDescription = stringResource(
                                        if (pb.isStarred) R.string.android_player_unstar_cd else R.string.android_player_star_cd,
                                    ),
                                    tint = if (pb.isStarred) colors.accentText else MiniPlayerSecondary,
                                )
                            }
                        }
                    }
                }

                val showPause = pb.isPlaying || (!isRemote && pb.playWhenReady && (pb.isBuffering || pb.isSeekPending))
                val play = playControl(notice, pb.title, showPause)
                MiniPlayerButton(
                    rowActive = rowActive,
                    enabled = play.enabled,
                    onClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        play.press(onTogglePlayPause, onRecover)
                    },
                ) {
                    PlayControlIcon(
                        control = play,
                        tint = if (idle && pb.queueTrackIds.isEmpty()) MiniPlayerSecondary else MiniPlayerMint,
                        size = 28.dp,
                        modifier = Modifier.alpha(play.alpha),
                    )
                }
            }
            if (idle) {
                Spacer(Modifier.height(24.dp))
            } else {
                PlaybackSeekBar(
                    trackId = pb.currentTrackId,
                    deviceId = controlledDevice?.deviceId,
                    playbackPositionMs = playbackPositionMs,
                    durationMs = pb.durationMs,
                    bufferedPositionMs = pb.bufferedPositionMs,
                    onSeekTo = onSeekTo,
                    miniPlayerHeightPx = playerHeightPx,
                )
            }
        }
        SeamLightBar(
            active = pb.isBuffering || state.activeAcquisitionsCount > 0,
            modifier = Modifier.padding(horizontal = 16.dp),
        )
    }
}
