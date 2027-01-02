package org.soulbeet.app.ui

import android.app.Activity
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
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
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Cast
import androidx.compose.material.icons.filled.CastConnected
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.StateFlow
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.DeviceMove
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.LibraryTracksQueue
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.MUSIC_RESULTS
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.PlaybackOrigin
import org.soulbeet.app.R
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.holdsRequests
import org.soulbeet.app.data.moodTrouble
import org.soulbeet.app.decisionsOff
import org.soulbeet.app.musicPlace
import org.soulbeet.app.playingSong
import org.soulbeet.app.ui.components.DecisionSize
import org.soulbeet.app.ui.components.DiscoveryCurationRow
import org.soulbeet.app.ui.components.HeaderLogo
import org.soulbeet.app.ui.components.HeaderLogoGap
import org.soulbeet.app.ui.components.HeaderRow
import org.soulbeet.app.ui.components.HeaderTarget
import org.soulbeet.app.ui.components.OfflinePairOr
import org.soulbeet.app.ui.components.takesFocus
import org.soulbeet.app.ui.components.rememberStripOpener
import org.soulbeet.app.withoutLeavingSongs
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.CatalogNoticeActions
import org.soulbeet.app.ui.components.CompactStarBadge
import org.soulbeet.app.ui.components.AlbumDeleteGuardSheet
import org.soulbeet.app.ui.components.LocalClips
import org.soulbeet.app.ui.components.LocalPageEnd
import org.soulbeet.app.ui.components.MultiListenerGuardSheet
import org.soulbeet.app.ui.components.MusicStrip
import org.soulbeet.app.ui.components.PickNoticeCard
import org.soulbeet.app.ui.components.PickNoticeTime
import org.soulbeet.app.ui.components.PickNoticePopup
import org.soulbeet.app.ui.components.PlaybackNoticeLine
import org.soulbeet.app.ui.components.PlaybackSeekBar
import org.soulbeet.app.ui.components.SeamLightBar
import org.soulbeet.app.ui.components.SoulbeetPixelLogo
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.WithCovers
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.LocalOpenOneStarDeletion
import org.soulbeet.app.ui.components.PageNotices
import org.soulbeet.app.ui.components.hidesSongTools
import org.soulbeet.app.ui.components.noticeWords
import org.soulbeet.app.ui.components.overlapping
import org.soulbeet.app.ui.components.playControl
import org.soulbeet.app.ui.components.forPlaylist
import org.soulbeet.app.ui.components.rememberIsReducedMotionEnabled
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.app.ui.screens.findActivity
import org.soulbeet.app.ui.screens.AddToPlaylistSheet
import org.soulbeet.app.ui.screens.AlbumEditionsSheet
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.CatalogPageSheet
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.app.ui.screens.DeviceActions
import org.soulbeet.app.ui.screens.DevicesSheet
import org.soulbeet.app.ui.screens.DirectSearchActions
import org.soulbeet.app.ui.screens.DirectSearchPage
import org.soulbeet.app.ui.screens.DiscoverScreen
import org.soulbeet.app.ui.screens.DiscoveryMixSettings
import org.soulbeet.app.ui.screens.DownloadOptionsSheet
import org.soulbeet.app.ui.screens.FirstSongsActions
import org.soulbeet.app.ui.screens.HomeScreen
import org.soulbeet.app.ui.screens.KeepsTypedLink
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.app.ui.screens.LinkDeviceSheet
import org.soulbeet.app.ui.screens.LiveShareCard
import org.soulbeet.app.ui.screens.MemberActions
import org.soulbeet.app.ui.screens.MixDetailSheet
import org.soulbeet.app.ui.screens.MoodBar
import org.soulbeet.app.ui.screens.NotificationActions
import org.soulbeet.app.ui.screens.NotificationsSheet
import org.soulbeet.app.ui.screens.NowPlayingSheet
import org.soulbeet.app.ui.screens.OfflineQuestionDialog
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.app.ui.screens.OnboardingScreen
import org.soulbeet.app.ui.screens.SearchMore
import org.soulbeet.app.ui.screens.SearchScreen
import org.soulbeet.app.ui.screens.SearchTopBar
import org.soulbeet.app.ui.screens.SearchView
import org.soulbeet.app.ui.screens.SettingsSheet
import org.soulbeet.app.ui.screens.rememberSearchList
import org.soulbeet.app.ui.screens.ShareBottomSheet
import org.soulbeet.app.ui.screens.ShareCaptureSheet
import org.soulbeet.app.ui.screens.ShareHistorySheet
import org.soulbeet.app.ui.screens.SharedBatchSheet
import org.soulbeet.app.ui.screens.TrackSoundSheet
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.app.ui.screens.whyHeld
import org.soulbeet.media.FailureAction
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import kotlin.math.abs
import kotlin.math.roundToInt
import org.soulbeet.app.playsSong
import org.soulbeet.app.ui.components.PlayControlDisc
import org.soulbeet.app.ui.components.PlaySize

@Composable
fun SoulbeetApp(
    viewModel: MainViewModel,
    onLaunchCustomTab: (String) -> Boolean = { false },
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

            !state.config.isConfigured || state.signingBackIn -> {
                OnboardingScreen(
                    initialServerUrl = state.config.serverUrl,
                    accountName = state.config.username.takeIf { state.signingBackIn },
                    onCancel = viewModel::cancelSignInAgain,
                    connecting = state.connecting,
                    failed = state.failedSignIn,
                    pairingState = pairingState,
                    oidcState = oidcState,
                    hasPendingSharedLink = shareCaptureState.pendingSharedTextWhileSignedOut != null,
                    onServerUrlChanged = viewModel::probeServerSsoOptions,
                    onAddressEdited = viewModel::forgetSignInFailure,
                    onPairingEdited = viewModel::forgetPairingFailure,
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
                CompositionLocalProvider(
                    LocalOpenOneStarDeletion provides viewModel::openOneStarSetting,
                    LocalClips provides viewModel.clips.takeIf { state.offersClips && !state.isRemoteControlling },
                ) {
                    WithCovers(state.keepsCovers == true, state.config.offlineOnly) {
                        MainStudioShell(
                            state = state,
                            vibeStudioState = vibeStudioState,
                            viewModel = viewModel,
                        )
                    }
                }
            }
        }

        if (state.config.isConfigured && !state.signingBackIn && shareCaptureState.isOpen) {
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
    sessionPrompt: @Composable () -> Unit = {},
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
                Column {
                    topBar()
                    sessionPrompt()
                }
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

/** One target below whichever header the page uses. Long translations put the action on the next line. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SessionPrompt(state: AppUiState, onSignIn: () -> Unit) {
    if (!state.needsSignIn || state.config.offlineOnly) return
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    FlowRow(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.surfaceLow)
            .clickable(role = Role.Button, onClick = onSignIn)
            .semantics { liveRegion = LiveRegionMode.Polite }
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
            .heightIn(min = 48.dp)
            .padding(horizontal = 16.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
    ) {
        Text(
            text = stringResource(R.string.errors_session_expired),
            modifier = Modifier.align(Alignment.CenterVertically).padding(end = 12.dp),
            style = type.bodySm,
            color = colors.textPrimary,
        )
        Text(
            text = stringResource(R.string.android_onboarding_sign_in),
            modifier = Modifier.align(Alignment.CenterVertically),
            style = type.body,
            color = colors.leafText,
        )
    }
}

/** Above the lowest bar of the page, whichever bars it has. */
internal fun Modifier.undoNoticePlace(page: PaddingValues): Modifier =
    padding(start = 16.dp, end = 16.dp, bottom = page.calculateBottomPadding() + 16.dp)

@Composable
private fun rememberFirstSongsActions(viewModel: MainViewModel): FirstSongsActions {
    val browser = LocalUriHandler.current
    return remember(viewModel, browser) {
        FirstSongsActions(
            changeLink = viewModel.firstSongs::changeLink,
            preview = viewModel.firstSongs::preview,
            findSong = { viewModel.selectTab(AppTab.SEARCH) },
            viewActivity = { viewModel.setShowTransfersSheet(true) },
            openSettings = { page ->
                val address = viewModel.firstSongs.websiteAddress(page)
                runCatching { browser.openUri(address) }.onFailure { viewModel.showWebsiteAddress(address) }
            },
            retry = { viewModel.triggerManualSync() },
            goOnline = viewModel::goOnlineForSongs,
            openLibrary = { viewModel.selectTab(AppTab.LIBRARY) },
            check = viewModel.firstSongs::check,
            stands = viewModel.firstSongs::stands,
        )
    }
}

/** Tells the previews which rows are in front. What covers them or takes them away ends a preview. */
@Composable
private fun ShowsClips(state: AppUiState, overlays: List<Boolean>, isDirect: Boolean, viewModel: MainViewModel) {
    val capture by viewModel.shareCaptureState.collectAsStateWithLifecycle()
    val page = state.catalogPages.lastOrNull()?.turn
    // What was open when the page came lies below it.
    val below = remember(page) { overlays }
    val isCovered = capture.isOpen || overlays.indices.any { overlays[it] && (page == null || !below[it]) }
    val view = when {
        LocalClips.current == null || isCovered -> null
        page != null -> page
        state.selectedTab == AppTab.SEARCH && !isDirect -> MUSIC_RESULTS
        else -> null
    }
    LaunchedEffect(view) { viewModel.clips.show(view) }
    val activity = LocalContext.current.findActivity()
    DisposableEffect(viewModel) {
        onDispose { if (activity?.isChangingConfigurations != true) viewModel.clips.show(null) }
    }
}

@Composable
private fun MainStudioShell(
    state: AppUiState,
    vibeStudioState: org.soulbeet.app.data.VibeStudioUiState,
    viewModel: MainViewModel,
) {
    val context = LocalContext.current
    val deviceMove by viewModel.deviceMove.collectAsStateWithLifecycle()
    KeepsTypedLink(state, viewModel.firstSongs::changeLink, viewModel.firstSongs::stands)
    val hasMiniPlayer = state.effectivePlayback.currentTrackId != null || state.isRemoteControlling
    val sourcePick by viewModel.sourcePicks.shown.collectAsStateWithLifecycle()
    val pickNotice by viewModel.sourcePicks.notice.collectAsStateWithLifecycle()
    val shareInbox by viewModel.shareInbox.state.collectAsStateWithLifecycle()
    val direct by viewModel.direct.ui.collectAsStateWithLifecycle()
    val isDirect = direct.isOpen && state.selectedTab == AppTab.SEARCH
    // Known before its page opens, so that nothing has to move there.
    val asksServices = state.selectedTab == AppTab.SEARCH && state.config.isConfigured && !state.config.offlineOnly
    LaunchedEffect(asksServices) { if (asksServices) viewModel.direct.lookForServices() }
    val found by viewModel.direct.picks.shown.collectAsStateWithLifecycle()
    val searchList = rememberSearchList(state.searchQuery)
    // The link that was pressed is gone with its page.
    var triesSources by remember { mutableStateOf(false) }
    val openSources = { byLink: Boolean ->
        triesSources = byLink
        viewModel.openSources()
    }
    // The bar of Sources, which nothing may cover.
    var directBar by remember { mutableStateOf(0.dp) }
    var isTyping by remember { mutableStateOf(false) }
    // What is said at the top stands below Undo while that is there.
    val undoStands = remember { mutableStateOf<Rect?>(null) }
    val viewTransfers = { viewModel.setShowTransfersSheet(true) }
    val links = LocalUriHandler.current
    val catalogActions = remember(viewModel, links, viewTransfers) {
        CatalogActions(
            pressSong = viewModel::pressRemoteTrack,
            pressAlbum = viewModel::pressRemoteAlbum,
            playAlbum = viewModel::playRemoteAlbum,
            getSong = viewModel::getRemoteTrack,
            getAlbum = viewModel::downloadRemoteAlbum,
            chooseSong = viewModel::openDownloadOptions,
            chooseAlbum = viewModel::openDownloadOptions,
            openSong = viewModel::openRemoteTrack,
            chooseEdition = { viewModel.openAlbumEditions(it.id, it.title, it.artist) },
            openAlbum = viewModel::openRemoteAlbum,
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

    val otherOverlays = listOf(
        vibeStudioState.hasOpenModal,
        sourcePick != null,
        state.sharedBatch.isOpen,
        shareInbox.isOpen,
        state.shareHistory.isOpen,
        state.shareSheet != null,
        state.albumDeletion != null,
        state.albumEditions != null,
        state.songRemoval != null,
        state.addToPlaylist != null,
        state.selectedContainer != null,
        state.selectedMixDetail != null,
        state.showChangePasswordDialog,
        state.showSettingsSheet,
        state.showTransfersSheet,
        state.showConnectSheet,
        state.showQueueSheet,
        state.showNowPlayingSheet,
        state.showAllMomentsSheet,
        state.showTimeCapsulesSheet,
        state.showCultureEditor,
    )
    val hasOpenOverlay = state.catalogPages.isNotEmpty() || otherOverlays.any { it }
    ShowsClips(state, otherOverlays, isDirect, viewModel)

    BackHandler(enabled = hasOpenOverlay) {
        when {
            vibeStudioState.soundSheetSeed != null -> viewModel.dismissTrackSoundSheet()
            vibeStudioState.showSaveMixSheet || vibeStudioState.editingMix != null -> viewModel.dismissLivingMixEditor()
            sourcePick != null ->
                if (state.showTransfersSheet) viewModel.setShowTransfersSheet(false) else viewModel.sourcePicks.hide()
            state.addToPlaylist != null -> viewModel.dismissAddToPlaylist()
            state.sharedBatch.isOpen -> viewModel.closeSharedBatch()
            shareInbox.isOpen -> viewModel.shareInbox.close()
            state.shareHistory.isOpen -> viewModel.closeShareHistory()
            state.shareSheet != null -> if (!state.shareSheet.isSubmitting) viewModel.closeShareSheet()
            state.albumEditions != null -> viewModel.dismissAlbumEditions()
            state.albumDeletion != null -> viewModel.dismissAlbumGuardSheet()
            state.songRemoval != null -> viewModel.dismissGuardSheet()
            state.catalogPages.isNotEmpty() -> viewModel.closeCatalogPage()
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
        sessionPrompt = { SessionPrompt(state, viewModel::signInAgain) },
        topBar = {
            // Devices also opens the member remote on a phone with no queue or other devices.
            val showConnectAction = !state.config.offlineOnly
            val playingElsewhere = state.isRemoteControlling || state.playback.castName != null
            if (state.selectedTab == AppTab.SEARCH) {
                SearchTopBar(
                    query = if (isDirect) direct.words else state.searchQuery,
                    offlineOnly = state.config.offlineOnly,
                    busy = if (isDirect) found?.view?.searching == true else state.isSearching || state.catalog.isRunning,
                    onQueryChange = if (isDirect) viewModel.direct::type else viewModel::onSearchQueryChanged,
                    onSubmit = { words -> if (isDirect) viewModel.searchSources() else viewModel.submitSearch(words) },
                    view = if (isDirect) SearchView.SOURCES else SearchView.MUSIC,
                    onView = { if (it == SearchView.SOURCES) openSources(false) else viewModel.closeSources() },
                    onTyping = { isTyping = it },
                ) {
                    SearchMore(
                        offline = state.offlineShown,
                        unreadNotifications = shareInbox.inbox.unread,
                        activeTransfers = state.activeTransfersCount,
                        needsAttentionTransfers = state.needsAttentionTransfersCount,
                        showConnectAction = showConnectAction,
                        isRemoteControlling = playingElsewhere,
                        onOpenConnect = { viewModel.setShowConnectSheet(true) },
                        onOpenNotifications = viewModel.shareInbox::open,
                        onOpenTransfers = { viewModel.setShowTransfersSheet(true) },
                        onGoOnline = { viewModel.setOfflineOnly(false) },
                        onOpenSettings = { viewModel.setShowSettingsSheet(true) },
                    )
                }
                return@StudioScaffold
            }
            SoulbeetTopAppBar(
                title = stringResource(state.selectedTab.labelRes()),
                offline = state.offlineShown,
                unreadNotifications = shareInbox.inbox.unread,
                activeTransfers = state.activeTransfersCount,
                needsAttentionTransfers = state.needsAttentionTransfersCount,
                showConnectAction = showConnectAction,
                isRemoteControlling = playingElsewhere,
                onOpenConnect = { viewModel.setShowConnectSheet(true) },
                onOpenNotifications = viewModel.shareInbox::open,
                onOpenTransfers = { viewModel.setShowTransfersSheet(true) },
                onGoOnline = { viewModel.setOfflineOnly(false) },
                onOpenSettings = { viewModel.setShowSettingsSheet(true) },
            )
        },
        bottomBar = {
            val shapingMood = state.selectedTab == AppTab.DISCOVER &&
                vibeStudioState.discoverMode == DiscoverStudioMode.PLAY_A_MOOD
            Column(Modifier.fillMaxWidth()) {
                val safeEdges = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)
                if (shapingMood) {
                    MoodBar(
                        stage = vibeStudioState.moodStage(state.config.moodTrouble()),
                        librarySongs = vibeStudioState.moodPreview.librarySongs,
                        tier = vibeStudioState.capabilities?.tier,
                        starting = vibeStudioState.startingMood,
                        editing = vibeStudioState.tuningMix != null,
                        onPlay = { viewModel.playMood() },
                        onRetry = viewModel::retryMood,
                        onReset = viewModel::resetMoodFilter,
                        onGoOnline = { viewModel.setOfflineOnly(false) },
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
                        move = deviceMove,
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
                        onPlayMix = viewModel::pressMix,
                        onOpenTriage = { viewModel.selectTab(AppTab.DISCOVER) },
                        onOpenPlaylist = viewModel::openPlaylistDetail,
                        onPlayTrack = { track -> viewModel.playTrack(track, sourceLabel = quickPlayLabel) },
                        onQuickPlayHeart = viewModel::toggleQuickPlayHeart,
                        onAddToPlaylist = viewModel::openAddToPlaylist,
                        onShareTrack = viewModel::openShareTrack,
                        onPlayNextTrack = viewModel::enqueueTrackNext,
                        onAddTrackToQueue = viewModel::enqueueTrackLast,
                        onStartTrackRadio = viewModel::startTrackRadioForTrack,
                        onSoundProfileTrack = viewModel::openTrackSoundProfile,
                        onGoToTrackAlbum = viewModel::openAlbumForTrack,
                        onGoToTrackArtist = viewModel::openArtistForTrack,
                        onTriggerSync = { viewModel.triggerManualSync() },
                        firstSongs = rememberFirstSongsActions(viewModel),
                    )
                }

                AppTab.DISCOVER -> DiscoverScreen(
                    state = state,
                    artAuthority = viewModel.artAuthority,
                    bottomContentPadding = contentPadding,
                    onOpenMix = viewModel::openMixDetail,
                    onPlayMix = viewModel::pressMix,
                    onStartMix = viewModel::playContextualMix,
                    onRefreshDiscover = viewModel::refreshDiscoverNow,
                    onGoOnline = { viewModel.setOfflineOnly(false) },
                    onPreviewTriageCard = viewModel::playTriageFrom,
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
                    onSaveAsNewLivingMix = viewModel::saveAsNewLivingMix,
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
                    DisposableEffect(Unit) {
                        viewModel.direct.cameIntoSight()
                        onDispose(viewModel.direct::wentOutOfSight)
                    }
                    DirectSearchPage(
                        direct = direct,
                        shown = found,
                        held = whyHeld(state.holdsRequests, state.config.offlineOnly),
                        offlineOnly = state.config.offlineOnly,
                        isAdmin = state.isAdmin,
                        actions = DirectSearchActions(
                            onSearch = viewModel::searchSources,
                            onScope = viewModel.direct::setScope,
                            onService = viewModel.direct::toggle,
                            onViewTransfers = viewTransfers,
                            onGoOnline = { viewModel.setOfflineOnly(false) },
                            onBack = viewModel::closeSources,
                        ),
                        pageEnd = contentPadding.calculateBottomPadding(),
                        takesBack = !hasOpenOverlay,
                        onBarHeight = { directBar = it },
                        takesFocus = triesSources,
                        isTyping = { isTyping },
                    )
                } else SearchScreen(
                    state = state,
                    artAuthority = viewModel.artAuthority,
                    bottomContentPadding = contentPadding,
                    onSubmitQuery = viewModel::submitSearch,
                    onClearRecents = viewModel::clearRecentSearches,
                    onSelectFilter = viewModel::setSearchFilter,
                    onPlayTrack = { track -> viewModel.playTrack(track, sourceLabel = "Search") },
                    onPressTrack = viewModel::pressSearchTrack,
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
                    isTyping = { isTyping },
                    list = searchList,
                    catalog = catalogActions,
                    onSearchDeepCatalog = viewModel::searchDeepCatalogMusicBrainz,
                    noticeActions = CatalogNoticeActions(
                        onTryAgain = viewModel::askCatalogAgain,
                        onMusicBrainz = viewModel::askMusicBrainzInstead,
                        onDefault = viewModel::askUsualCatalog,
                        onTrySources = { openSources(true) },
                        onSettings = { viewModel.setShowSettingsSheet(true) },
                        onShowAll = { viewModel.setSearchFilter(SearchFilter.ALL) },
                    ),
                    onOpenMix = viewModel::openMixDetail,
                    onPlayMix = viewModel::pressMix,
                )

                AppTab.LIBRARY -> LibraryScreen(
                    state = state,
                    artAuthority = viewModel.artAuthority,
                    bottomContentPadding = contentPadding,
                    onSetOffline = { viewModel.setOfflineOnly(it, inPlace = true) },
                    onChooseFolder = viewModel::setDownloadFolder,
                    onSelectCategory = viewModel::setLibraryCategory,
                    onOpenPlaylist = viewModel::openPlaylistDetail,
                    onOpenAlbum = viewModel::openAlbumDetail,
                    onOpenArtist = viewModel::openArtistDetail,
                    onTogglePin = viewModel::togglePin,
                    onPlayQueue = { tracks, startIndex, sourceLabel ->
                        viewModel.playQueue(tracks, startIndex, sourceLabel)
                    },
                    onPlayTriageCard = viewModel::playTriageFrom,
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
                    onFindSong = { viewModel.selectTab(AppTab.SEARCH) },
                    onLibraryTrackQueryChange = viewModel.libraryTracks::type,
                    onSelectLibraryTrackSort = viewModel.libraryTracks::sortBy,
                    onToggleLibraryTrackSortOrder = viewModel.libraryTracks::reverse,
                    onLoadMoreLibraryTracks = viewModel.libraryTracks::loadMore,
                    onRetryLibraryTracks = viewModel.libraryTracks::retry,
                    onPlayAllLibraryTracks = { viewModel.libraryTracks.play(LibraryTracksQueue.PLAY_ALL) },
                    onPlayShuffledLibraryTracks = { viewModel.libraryTracks.play(LibraryTracksQueue.SHUFFLE) },
                    onSubmitLibraryTrackQuery = viewModel.libraryTracks::submit,
                    onPlayLibraryTrack = viewModel::playLibraryTrack,
                    onTakeOffFavorites = viewModel::takeOffFavorites,
                    onPlayStarredTrack = viewModel::playStarredTrack,
                    onPlayAllStarredTracks = viewModel::playAllStarredTracks,
                    onPlayShuffledStarredTracks = viewModel::playShuffledStarredTracks,
                    onOpenMix = viewModel::openMixDetail,
                    onTriggerSync = {
                        viewModel.triggerManualSync(
                            aboveTracks = viewModel.uiState.value.libraryCategory == LibraryCategory.TRACKS,
                        )
                    },
                    onRetryStats = viewModel::loadLibraryInsights,
                    onRetryOneStar = viewModel::loadOneStarDeletion,
                    onPlaySong = viewModel::playSongFromStats,
                )
            }
            val page = PaddingValues(
                top = contentPadding.calculateTopPadding(),
                bottom = contentPadding.calculateBottomPadding() + if (isDirect) directBar else 0.dp,
            )
            PickNoticeTime(pickNotice, viewModel.sourcePicks::dismissNotice)
            PageNotices(
                undoNotice = state.undoNotice,
                onUndo = viewModel::undo,
                page = page,
                of = state.selectedTab to isDirect,
                high = undoStands,
            ) {
                pickNotice?.takeIf { !hasOpenOverlay }?.let { notice ->
                    PickNoticeCard(notice, viewTransfers, viewModel.sourcePicks::dismissNotice)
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
            onRate = { rating ->
                val id = state.effectivePlayback.currentTrackId ?: return@NowPlayingSheet
                viewModel.rateTrack(id, rating, state.effectiveDiscoveryInfo?.id)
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
            onClickPlayingFrom = viewModel::navigateFromNowPlayingSource,
            onClickTitleOrAlbum = viewModel::navigateFromNowPlayingAlbum,
            onClickArtist = viewModel::navigateFromNowPlayingArtist,
            onToggleLyrics = { viewModel.setShowLyricsPanel(!state.showLyricsPanel) },
            onFetchLyrics = viewModel::onLyricsAction,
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
            move = deviceMove,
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
        val question by viewModel.moveQuestion.collectAsStateWithLifecycle()
        // Observe the reset too. The view model stops polling and clears the music in the background.
        val members by viewModel.memberRemote.state.collectAsStateWithLifecycle(minActiveState = Lifecycle.State.CREATED)
        DevicesSheet(
            members = members,
            state = state,
            move = deviceMove,
            question = question,
            artAuthority = viewModel.artAuthority,
            actions = remember(viewModel) {
                DeviceActions(
                    moveTo = viewModel::transferPlaybackToDevice,
                    control = { id -> id?.let(viewModel::selectRemoteDeviceToControl) ?: viewModel.switchToLocalControl() },
                    closeQuestion = viewModel::closeMoveQuestion,
                    tryAgain = viewModel::moveMusicAgain,
                    stay = viewModel::keepMusicHere,
                    rename = viewModel::renameConnectDevice,
                    reconnect = { viewModel.reconnectConnect(force = true) },
                    goOnline = { viewModel.setOfflineOnly(false) },
                    members = with(viewModel.memberRemote) {
                        MemberActions(::grant, ::revoke, ::control, ::refresh)
                    },
                )
            },
            onDismiss = { viewModel.setShowConnectSheet(false) },
            onDismissNotice = viewModel::dismissNotice,
        )
    }

    val linkDevice by viewModel.linkDeviceState.collectAsStateWithLifecycle()
    if (state.showSettingsSheet) {
        val history by viewModel.discoveryHistory.collectAsStateWithLifecycle()
        SettingsSheet(
            state = state,
            onDismiss = { viewModel.setShowSettingsSheet(false) },
            onToggleOled = viewModel::toggleOledMode,
            onToggleFollowPlayingDevice = viewModel::setFollowPlayingDevice,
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
            onToggleWordTiming = viewModel::setLrclibWordTiming,
            onRetryLibraryPreferences = viewModel::loadLibraryPreferences,
            onChangeOneStar = viewModel::setOneStarDeletion,
            onRetryOneStar = viewModel::loadOneStarDeletion,
            onOpenShareHistory = viewModel::openShareHistory,
            onToggleShareNotifications = viewModel::setShareNotificationsEnabled,
            onOpenChangePassword = viewModel::openChangePasswordDialog,
            linkDeviceOpen = linkDevice != null,
            onOpenLinkDevice = viewModel::openLinkDevice,
            onDismissChangePassword = viewModel::dismissChangePasswordDialog,
            onSubmitChangePassword = viewModel::submitChangePassword,
            onTriggerSync = { viewModel.triggerManualSync() },
            onDrainOutbox = viewModel::drainOutboxNow,
            onRetryFailedOutbox = viewModel::retryFailedOutbox,
            onSignOut = viewModel::disconnectSession,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            onUndo = viewModel::undo,
        )
    }

    linkDevice?.let { link ->
        LinkDeviceSheet(
            state = link,
            onClose = viewModel::closeLinkDevice,
            onAgain = viewModel::linkDeviceAgain,
            onCheck = viewModel::checkLinkCodeAgain,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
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
            onRemoveOfflineCopy = viewModel::removeOfflineCopy,
            onUndo = viewModel::undo,
            onRefreshMix = { viewModel.refreshMix(mixDetail.mix.slug) },
            onSaveAsPlaylist = { name, comment ->
                viewModel.createPlaylist(name, comment, mixDetail.tracks.forPlaylist())
            },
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
            onUndo = viewModel::undo,
            artAuthority = viewModel.artAuthority,
            onDismiss = viewModel::closeContainerDetail,
            onPlayAll = {
                val isPlaylist = detail.kind == ContainerKind.USER_PLAYLIST ||
                    detail.kind == ContainerKind.SMART_PLAYLIST
                val origin = if (isPlaylist) {
                    PlaybackOrigin.Playlist(
                        playlistId = detail.id,
                        sleeveSlug = resolvePlaylistSleeveSlug(detail.slug, detail.playlistKind),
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
                            sleeveSlug = resolvePlaylistSleeveSlug(detail.slug, detail.playlistKind),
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
                        sleeveSlug = resolvePlaylistSleeveSlug(detail.slug, detail.playlistKind),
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
            onRemoveOfflineCopy = {
                detail.pinTarget?.let { target -> viewModel.removeOfflineCopy(target, detail.title) }
            },
            onAddAllToQueue = { viewModel.enqueueTracksLast(detail.tracks, sourceLabel = detail.title) },
            onAddAllToPlaylist = {
                viewModel.addSongsToPlaylist(detail.title, detail.artist, detail.tracks.forPlaylist())
            },
            onOpenEditions = { viewModel.openAlbumEditions(detail.id, detail.title, detail.artist) },
            onDuplicatePlaylist = {
                viewModel.createPlaylist(copyName, detail.comment, detail.tracks.forPlaylist())
            },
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
    CatalogPageSheet(
        pages = state.catalogPages,
        state = state,
        actions = catalogActions,
        onBack = viewModel::closeCatalogPage,
        onRetry = viewModel::retryCatalogPage,
        onAlbumsSeen = viewModel::sawArtistAlbums,
        onShowLate = viewModel::showLateAlbums,
        onSettings = {
            viewModel.closeCatalogPages()
            viewModel.setShowSettingsSheet(true)
        },
        onDismissNotice = viewModel::dismissNotice,
        pickNotice = noticeInSheet,
    )

    sourcePick?.let { shown ->
        DownloadOptionsSheet(
            shown = shown,
            isHeld = state.holdsRequests,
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
            onPickSource = viewModel::pickSource,
            onAskAgain = viewModel::askAgain,
            onDismissWaiting = viewModel::dismissWaiting,
            onReviewDiscard = viewModel::reviewDiscard,
            onCheckDiscardAgain = viewModel::checkDiscardAgain,
            onConfirmDiscard = viewModel::confirmDiscard,
            onCloseDiscardReview = viewModel::closeDiscardReview,
            onFindMatches = viewModel::findTransferMatches,
            onCloseMatchPicker = viewModel::closeMatchPicker,
            onEditMatchDraft = viewModel::editMatchDraft,
            onResolveImportChoice = viewModel::resolveImportChoice,
            onCheckLibrary = viewModel::checkLibrary,
            onDiagnose = viewModel::diagnoseTransfer,
            importActions = viewModel.libraryImportActions,
            onReconnect = viewModel::reconnectTransfers,
            onGoOnline = { viewModel.setOfflineOnly(false) },
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
        )
    }

    state.songRemoval?.let { removal ->
        MultiListenerGuardSheet(
            removal = removal,
            oneStarMayDelete = !state.oneStar.surelyOff,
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
            oneStarMayDelete = !state.oneStar.surelyOff,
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
            onGoOnline = { viewModel.setOfflineOnly(false) },
        )
    }

    if (shareInbox.isOpen) {
        NotificationsSheet(
            inbox = shareInbox.inbox,
            offline = state.offlineShown,
            artAuthority = viewModel.artAuthority,
            notice = state.notice,
            onDismissNotice = viewModel::dismissNotice,
            actions = NotificationActions(
                close = viewModel.shareInbox::close,
                markAllRead = viewModel.shareInbox::markAllRead,
                retry = viewModel.shareInbox::retry,
                open = viewModel::openNotification,
                dismiss = viewModel.shareInbox::dismiss,
                goOnline = { viewModel.setOfflineOnly(false) },
            ),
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
            playsSong = state::playsSong,
            onPlayTrack = viewModel::playSharedBatchTrack,
            onPlayTrackNext = viewModel::enqueueSharedBatchTrackNext,
            onAddTrackToQueue = viewModel::enqueueSharedBatchTrackLast,
            onAddToPlaylist = viewModel::openSharedTrackPlaylistPicker,
        )
    }

    state.addToPlaylist?.let { songs ->
        AddToPlaylistSheet(
            songs = songs,
            account = state.config.account,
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

    state.offlineQuestion?.let { question ->
        OfflineQuestionDialog(
            question = question,
            onAgree = { viewModel.offlineMode.agree() },
            onClose = viewModel.offlineMode::closeQuestion,
        )
    }

    // What was refused is said at once, also while a card is there.
    val refused = state.notice?.isError == true && !hasOpenOverlay
    if (!hasOpenOverlay && (shareInbox.card == null || refused)) {
        FloatingNotice(state.notice, undoStands, viewModel::dismissNotice)
    }

    shareInbox.card?.takeIf { !refused }?.let { live ->
        val lowest = remember { floatArrayOf(0f) }
        undoStands.value?.let { lowest[0] = maxOf(lowest[0], it.bottom) }
        val statusBar = WindowInsets.statusBars.getTop(LocalDensity.current)
        Popup(
            alignment = Alignment.TopCenter,
            offset = IntOffset(0, (lowest[0].roundToInt() - statusBar).coerceAtLeast(0)),
            properties = PopupProperties(
                focusable = false,
                dismissOnBackPress = false,
                dismissOnClickOutside = false,
                clippingEnabled = false,
            ),
        ) {
            LiveShareCard(live, onOpen = viewModel::openShareCard, onDismiss = viewModel.shareInbox::hideCard)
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
    offline: OfflineShown,
    unreadNotifications: Int,
    activeTransfers: Int,
    needsAttentionTransfers: Int,
    showConnectAction: Boolean,
    isRemoteControlling: Boolean,
    onOpenConnect: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenTransfers: () -> Unit,
    onGoOnline: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var pillHasFocus by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.canvas)
            .statusBarsPadding(),
    ) {
        HeaderRow { room ->
            Row(
                modifier = Modifier.weight(1f),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(HeaderLogoGap),
            ) {
                if (room.hasLogo) SoulbeetPixelLogo(size = HeaderLogo)
                Text(
                    text = title,
                    style = room.title,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.takesFocus(pillHasFocus && offline == OfflineShown.ONLINE),
                )
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(0.dp),
            ) {
                OfflinePairOr(offline, room.pair, onGoOnline, onFocus = { pillHasFocus = it }) { press ->
                    if (showConnectAction) {
                        IconButton(
                            onClick = { press(onOpenConnect) },
                            modifier = Modifier.size(HeaderTarget),
                        ) {
                            Icon(
                                imageVector = if (isRemoteControlling) Icons.Filled.CastConnected else Icons.Filled.Cast,
                                contentDescription = stringResource(R.string.player_devices_title),
                                tint = if (isRemoteControlling) colors.leafText else colors.textSecondary,
                            )
                        }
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
                    modifier = Modifier.size(HeaderTarget),
                ) {
                    Box(modifier = Modifier.fillMaxSize()) {
                        Icon(
                            imageVector = if (hasUnread) {
                                Icons.Rounded.Notifications
                            } else {
                                Icons.Rounded.NotificationsNone
                            },
                            contentDescription = notifDescription,
                            tint = if (hasUnread) colors.textPrimary else colors.textSecondary,
                            modifier = Modifier.align(Alignment.Center),
                        )
                        if (hasUnread) {
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier
                                    .align(Alignment.TopEnd)
                                    .padding(top = 7.dp, end = 5.dp)
                                    .heightIn(min = 16.dp)
                                    .widthIn(min = 16.dp)
                                    .clip(SoulbeetShapes.full)
                                    .background(colors.accentSolid)
                                    .border(1.dp, colors.canvas, SoulbeetShapes.full)
                                    .padding(horizontal = 4.dp, vertical = 1.dp)
                                    .clearAndSetSemantics {},
                            ) {
                                Text(
                                    text = notifBadgeText,
                                    style = type.monoXs.copy(fontSize = 9.sp, lineHeight = 11.sp),
                                    color = colors.textPrimary,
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
                    modifier = Modifier.size(HeaderTarget),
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
                                    .padding(top = 7.dp, end = 5.dp)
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

                IconButton(
                    onClick = onOpenSettings,
                    modifier = Modifier.size(HeaderTarget),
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
private fun Modifier.playerHighlight(alpha: Float, verticalInset: Dp, aroundDisc: Boolean = false): Modifier {
    val opacity = animateFloatAsState(alpha, tween(90), label = "Mini-player highlight")
    return drawBehind {
        if (opacity.value > 0f) {
            val color = Color.White.copy(alpha = opacity.value)
            val inset = verticalInset.toPx()
            if (aroundDisc) {
                drawCircle(color, size.minDimension / 2 + inset)
            } else {
                drawRoundRect(
                    color = color,
                    topLeft = Offset(0f, -inset),
                    size = Size(size.width, size.height + 2 * inset),
                    cornerRadius = CornerRadius(14.dp.toPx()),
                )
            }
        }
    }
}

@Composable
internal fun Modifier.playerFeedback(
    target: MutableInteractionSource,
    rowActive: Boolean,
    verticalInset: Dp = 0.dp,
    padding: PaddingValues = PaddingValues(0.dp),
    aroundDisc: Boolean = false,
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
    return playerHighlight(opacity, verticalInset, aroundDisc).padding(padding).hoverable(pointer)
}

/** Can neither be seen nor pressed, and nothing beside it moves. */
internal fun Modifier.leavesItsPlaceEmpty(empty: Boolean): Modifier = if (!empty) this else
    clearAndSetSemantics {}.focusProperties { canFocus = false }.layout { measurable, constraints ->
        val gone = measurable.measure(constraints)
        layout(gone.width, gone.height) {}
    }

/** Goes on for [free] past its own room, over places that are empty now. */
private fun Modifier.reachingBeside(free: Dp): Modifier = if (free == 0.dp) this else layout { measurable, constraints ->
    val line = measurable.measure(constraints.copy(maxWidth = constraints.maxWidth + free.roundToPx()))
    layout(line.width.coerceAtMost(constraints.maxWidth), line.height) { line.place(0, 0) }
}

/**
 * Lets the row reach to the edge of the bar, so that the button of Play is there as well. It takes
 * no value: a new one would be measured again under the pointer.
 */
private fun Modifier.reachingToTheEdge(): Modifier = layout { measurable, constraints ->
    val width = constraints.maxWidth + MiniPlayerSide.roundToPx()
    val row = measurable.measure(constraints.copy(minWidth = width, maxWidth = width))
    layout(constraints.maxWidth, row.height) { row.placeRelative(0, 0) }
}

private val MiniPlayerSide = 2.dp

// The 48 dp targets reach above the 44 dp row.
private val MiniPlayerReach = 4.dp
private val MiniPlayerOverlap = Modifier.overlapping(top = MiniPlayerReach, bottom = 0.dp)

/** Only the record moves, leaving the jacket and the song title in place. */
@Composable
private fun Record(playing: Boolean) {
    val reduced = rememberIsReducedMotionEnabled()
    val offset by animateFloatAsState(
        targetValue = if (playing || reduced) 0.54f else 0.40f,
        animationSpec = tween(if (playing) 210 else 170),
        label = "Record",
    )
    val label = LocalSoulbeetColors.current.leafSolid
    val grooves = remember {
        val rim = Color(0xFF151019)
        Brush.sweepGradient(listOf(rim, Color(0xFF494252), rim, Color(0xFF443F50), rim))
    }
    Box(Modifier.size(44.dp).drawBehind {
        val radius = size.width / 2 - 1.dp.toPx()
        val at = center.copy(x = center.x + radius * 2 * offset)
        drawCircle(Color.White.copy(alpha = 0.4f), radius, at)
        drawCircle(grooves, radius - 1.dp.toPx(), at)
        drawCircle(label, radius * 0.36f, at)
        drawCircle(Color.Black, radius * 0.08f, at)
    })
}

@Composable
private fun MiniPlayerButton(
    rowActive: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    /** Set for a disc: how far it stays away from the end of the 48 dp. */
    discEnd: Dp? = null,
    content: @Composable () -> Unit,
) {
    val action = remember { MutableInteractionSource() }
    val end = discEnd ?: 4.dp
    Box(
        modifier = modifier
            .then(MiniPlayerOverlap)
            .size(48.dp)
            .clickable(
                interactionSource = action,
                indication = null,
                enabled = enabled,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(start = 8.dp - end, end = end, top = 6.dp, bottom = 2.dp)
            // Its highlight has to be seen around the disc.
            .playerFeedback(action, rowActive, verticalInset = if (discEnd == null) 0.dp else 2.dp, aroundDisc = discEnd != null),
        contentAlignment = Alignment.Center,
    ) {
        content()
    }
}

/** How the reasons fit into the bar. The longest decides, so nothing changes from one to the next. */
private class MiniPlayerMessage(val castStays: Boolean, val style: TextStyle, val tryingFits: Boolean)

/** [room] is what the words and the buttons next to them share. The buttons of the song leave [songPlaces] empty. */
@Composable
private fun rememberMiniPlayerMessage(room: Dp, cast: Boolean, songPlaces: Int, style: TextStyle): MiniPlayerMessage {
    val reasons = (PlaybackFailure.entries.map { it.label } + PlaybackNotice.Retrying.label).map { stringResource(it) }
    val trying = stringResource(PlaybackNotice.Trying.label)
    val density = LocalDensity.current
    val measurer = rememberTextMeasurer()
    return remember(room, cast, songPlaces, style, reasons, trying, density) {
        fun fits(words: String, style: TextStyle, buttons: Int): Boolean {
            val width = measurer.measure(words, style.noticeWords, softWrap = false).size.width
            return with(density) { width.toDp() } <= room - 48.dp * buttons
        }
        val all = 1 + songPlaces + if (cast) 1 else 0
        val small = style.copy(fontSize = 12.sp)
        // Large letters may shrink further, but never below 12 dp.
        val smallest = style.copy(fontSize = maxOf(10f, 12f / density.fontScale).sp)
        val (buttons, size) = listOf(all to style, all to small, 1 to style, 1 to small)
            .firstOrNull { (buttons, size) -> (cast || buttons == 1) && reasons.all { fits(it, size, buttons) } }
            ?: (1 to smallest)
        MiniPlayerMessage(castStays = buttons > 1, style = size, tryingFits = fits(trying, style, all))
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
    modifier: Modifier = Modifier,
    onArtworkTint: ((Color) -> Unit)? = null,
    move: DeviceMove? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val haptics = LocalHapticFeedback.current
    val pb = state.effectivePlayback
    val place = state.musicPlace(LocalContext.current.resources, move)
    val opener = rememberStripOpener(state.showConnectSheet, place)
    val controlledDevice = state.controlledDevice
    val isRemote = controlledDevice != null
    val idle = isRemote && pb.currentTrackId == null
    val notice = pb.notice.takeUnless { idle }
    val hasConnectOnline = !state.config.offlineOnly && state.connectState?.connected == true
    val hasSiblingDevices = (state.connectState?.devices?.count { it.deviceId != state.config.deviceId } ?: 0) > 0

    // Drop comes with the first song of a player that had none, where a tap has opened it until now.
    val decisions = LocalSongDecisions.current
    val wasIdle = remember { booleanArrayOf(idle) }
    SideEffect {
        if (wasIdle[0] && !idle) decisions.cameBack()
        wasIdle[0] = idle
    }

    var playerHeightPx by remember { mutableIntStateOf(0) }

    BoxWithConstraints(modifier.fillMaxWidth().padding(horizontal = 12.dp).testTag("MiniPlayerCard")) {
        // The button is in the full player as well.
        val showConnect = !state.config.offlineOnly && maxWidth >= 336.dp
        val song = state.playingSong
        val compact = maxWidth <= 276.dp
        // The cover, the line above it and the progress begin here.
        val inside = if (compact) 6.dp else 10.dp
        val artistStyle = if (compact) type.bodySm.copy(fontSize = 12.sp, lineHeight = 16.sp) else type.bodySm
        // Drop and Keep have their two places with every song and with none.
        val songPlaces = 2
        val nameStarts = if (compact) 4.dp else 8.dp
        // Before the name of the song has less than 80 dp, its highlight ends with it.
        val nameEnds = (maxWidth - MiniPlayerSide * 2 - nameStarts * 2 - 44.dp - 48.dp * (1 + songPlaces + if (showConnect) 1 else 0) - 80.dp)
            .coerceIn(0.dp, 12.dp)
        val message = rememberMiniPlayerMessage(maxWidth - if (compact) 66.dp else 82.dp, showConnect, songPlaces, artistStyle)
        // A reason reaches into the places beside it. Their buttons go, nothing moves.
        val connectGivesWay = showConnect && notice.hidesSongTools && !message.castStays
        val freePlaces = when {
            idle && !showConnect -> songPlaces
            !notice.hidesSongTools || message.castStays -> 0
            else -> songPlaces + if (showConnect) 1 else 0
        }
        // Without a song the words need the room of the empty cover.
        val showsCover = !idle || maxWidth >= 440.dp
        val showRecord = !idle && maxWidth >= 412.dp && LocalDensity.current.fontScale <= 1.15f
        val trackPadding = if (maxHeight < 480.dp) 6.dp else 8.dp
        val stripPadding = if (maxHeight < 480.dp) 0.dp else 2.dp
        val topPadding = 6.dp
        Column(Modifier.onSizeChanged { playerHeightPx = it.height }) {
            MusicStrip(
                place = place,
                inside = inside,
                opener = opener,
                onOpen = onOpenConnect,
                announce = !state.showNowPlayingSheet && !state.showConnectSheet,
                modifier = Modifier.padding(top = stripPadding),
            )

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
                    .padding(start = MiniPlayerSide, end = MiniPlayerSide, top = topPadding)
                    .playerHighlight(if (rowActive) MiniPlayerHighlightAlpha else 0f, trackPadding)
                    .reachingToTheEdge(),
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
                            padding = PaddingValues(start = nameStarts, end = nameEnds),
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (showsCover) {
                        Box {
                            if (showRecord) Record(pb.isPlaying)
                            TrackArtwork(
                                coverArtId = pb.coverArtId,
                                artAuthority = artAuthority,
                                fallbackTitle = pb.title,
                                size = 44.dp,
                                modifier = Modifier.testTag("MiniPlayerArtwork"),
                                shape = SoulbeetShapes.xs,
                                onArtworkTint = onArtworkTint,
                            )
                        }
                        Spacer(modifier = Modifier.width(if (showRecord) nameStarts + 22.dp else nameStarts))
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
                            // The reason below is read with the title.
                            modifier = Modifier.testTag("MiniPlayerTitle")
                                .reachingBeside(if (idle) 48.dp * freePlaces else 0.dp)
                                .then(if (notice is PlaybackNotice.Failed) Modifier.clearAndSetSemantics {} else Modifier),
                        )
                        PlaybackNoticeLine(
                            notice = notice,
                            song = pb.title,
                            style = if (notice.hidesSongTools) message.style else artistStyle,
                            modifier = Modifier.reachingBeside(48.dp * freePlaces),
                            keepsLine = notice == PlaybackNotice.Trying && !message.tryingFits,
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
                        modifier = Modifier.focusRequester(opener.button).leavesItsPlaceEmpty(connectGivesWay),
                    ) {
                        Icon(
                            imageVector = if (isRemote || pb.castName != null) Icons.Filled.CastConnected else Icons.Filled.Cast,
                            contentDescription = stringResource(R.string.player_devices_title),
                            tint = when {
                                isRemote || pb.castName != null -> colors.leafText
                                hasConnectOnline && hasSiblingDevices -> colors.leafText.copy(alpha = 0.85f)
                                else -> MiniPlayerSecondary
                            },
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }

                if (song != null) {
                    DiscoveryCurationRow(
                        song = song,
                        size = DecisionSize.CIRCLES,
                        modifier = Modifier.leavesItsPlaceEmpty(notice.hidesSongTools),
                        off = state.decisionsOff.of(song),
                        onNext = onSkipNext,
                        reachesUp = MiniPlayerReach,
                        quietHeart = MiniPlayerSecondary,
                    )
                } else {
                    Spacer(Modifier.width(48.dp * songPlaces))
                }

                val showPause = pb.isPlaying || (!isRemote && pb.playWhenReady && (pb.isBuffering || pb.isSeekPending))
                val play = playControl(notice, pb.title, showPause)
                val isAway = state.awayDevice != null
                MiniPlayerButton(
                    rowActive = rowActive,
                    modifier = Modifier.semantics { if (isAway) disabled() },
                    enabled = play.enabled,
                    // The disc ends as far inside as the cover begins on the other side.
                    discEnd = inside - 2.dp,
                    onClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        play.press(onTogglePlayPause, onRecover)
                    },
                ) {
                    PlayControlDisc(play, PlaySize.MINI, isOff = isAway || (idle && pb.queueTrackIds.isEmpty()))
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
                    miniPlayerInside = inside,
                )
            }
        }
        SeamLightBar(
            active = pb.isBuffering || notice == PlaybackNotice.Trying || state.activeAcquisitionsCount > 0,
            modifier = Modifier.padding(horizontal = inside),
        )
    }
}
