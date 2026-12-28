package org.soulbeet.app.ui.screens

import org.soulbeet.app.ui.components.requestFocusIfPresent
import android.Manifest
import android.app.Activity
import android.app.NotificationManager
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.DocumentsContract
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.AccountCircle
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Explore
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.LibraryMusic
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Storage
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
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
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.app.ActivityCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import java.util.Locale
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DiscoveryHistoryState
import org.soulbeet.app.MainActivity
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.DeviceAudioStorage
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.ui.components.DecisionIcons
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.SheetUnderOneStarNotice
import org.soulbeet.app.ui.components.TextFieldDialogProperties
import org.soulbeet.app.ui.components.rememberPagePresses
import org.soulbeet.app.ui.components.textFieldDialogWidth
import org.soulbeet.app.ui.localizedDescription
import org.soulbeet.app.ui.localizedLabel
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.media.DEFAULT_ENDLESS_BATCH_SIZE
import org.soulbeet.media.DEFAULT_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.ENDLESS_FEEL_ADVENTUROUS
import org.soulbeet.media.ENDLESS_FEEL_BALANCED
import org.soulbeet.media.ENDLESS_FEEL_TIGHT
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.MAX_ENDLESS_BATCH_SIZE
import org.soulbeet.media.MAX_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.MIN_ENDLESS_BATCH_SIZE
import org.soulbeet.media.MIN_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.OfflineSyncWorker
import org.soulbeet.media.ReplayGainCalculator
import org.soulbeet.media.ReplayGainMode

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onToggleOled: (Boolean) -> Unit,
    onToggleFollowPlayingDevice: (Boolean) -> Unit = {},
    onSelectLocale: (String?) -> Unit = {},
    onSelectAutoSecondaryAction: (LibrarySecondaryAction) -> Unit,
    onSelectQualityProfile: (String) -> Unit,
    onSelectReplayGainMode: (String) -> Unit,
    onChangeReplayGainPreampDb: (Float) -> Unit,
    onToggleEndlessEnabled: (Boolean) -> Unit = {},
    onSelectEndlessFeel: (String) -> Unit = {},
    onChangeEndlessBatchSize: (Int) -> Unit = {},
    onChangeEndlessTriggerRemaining: (Int) -> Unit = {},
    onToggleEndlessIncludeDiscovery: (Boolean) -> Unit = {},
    onRetryEndless: () -> Unit,
    onResolveEndless: (Boolean) -> Unit,
    onResetEndlessTiming: () -> Unit,
    history: DiscoveryHistoryState,
    onChangeHistory: (Boolean) -> Unit,
    onRetryHistory: () -> Unit,
    discoveryMixSettings: @Composable () -> Unit = {},
    onOpenTasteAndWeather: () -> Unit,
    onSelectCacheQuota: (Long) -> Unit,
    onSelectDownloadFolder: (Uri?) -> Unit,
    onClearUnpinnedCache: () -> Unit,
    onToggleAutoPinDriveMix: (Boolean) -> Unit = {},
    onToggleAutoPinStarred: (Boolean) -> Unit = {},
    onToggleAutoPinWeeklyRadar: (Boolean) -> Unit = {},
    onToggleAutoPinActiveSeasonal: (Boolean) -> Unit = {},
    onToggleWifiOnlyAutoCache: (Boolean) -> Unit = {},
    onToggleAcceptShares: (Boolean) -> Unit,
    onToggleWordTiming: (Boolean) -> Unit = {},
    onRetryLibraryPreferences: () -> Unit,
    onOpenShareHistory: () -> Unit,
    onChangeOneStar: (Boolean) -> Unit = {},
    onRetryOneStar: () -> Unit = {},
    onToggleShareNotifications: (Boolean) -> Unit = {},
    onOpenChangePassword: () -> Unit,
    linkDeviceOpen: Boolean = false,
    onOpenLinkDevice: () -> Unit,
    onDismissChangePassword: () -> Unit,
    onSubmitChangePassword: (currentPassword: String, newPassword: String) -> Unit,
    onTriggerSync: () -> Unit,
    onDrainOutbox: () -> Unit,
    onRetryFailedOutbox: () -> Unit = onDrainOutbox,
    onSignOut: () -> Unit,
    notice: UiNotice? = state.notice,
    onDismissNotice: () -> Unit = {},
    onUndo: (key: String) -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    var showDisconnectConfirm by rememberSaveable { mutableStateOf(false) }
    val askToDisconnect = onceUncovered(linkDeviceOpen) { showDisconnectConfirm = true }
    var restoreFolderFocus by rememberSaveable { mutableStateOf(false) }
    val folderPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { result ->
        restoreFolderFocus = true
        result?.let(onSelectDownloadFolder)
    }
    var restoreNotificationFocus by rememberSaveable { mutableStateOf(false) }
    val notificationSettings = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        restoreNotificationFocus = true
    }
    var hasOsNotificationPermission by remember(context) {
        mutableStateOf(ShareNotificationManager.hasPostNotificationsPermission(context))
    }
    var hasPromptedNotificationPermission by remember(context) {
        mutableStateOf(MainActivity.hasPromptedNotificationPermission(context))
    }
    var permissionCheckRevision by remember { mutableStateOf(0) }
    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        restoreNotificationFocus = true
        hasOsNotificationPermission = granted || ShareNotificationManager.hasPostNotificationsPermission(context)
        hasPromptedNotificationPermission = true
        permissionCheckRevision += 1
    }
    DisposableEffect(lifecycleOwner, context) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                hasOsNotificationPermission = ShareNotificationManager.hasPostNotificationsPermission(context)
                hasPromptedNotificationPermission = MainActivity.hasPromptedNotificationPermission(context)
                permissionCheckRevision += 1
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    val canRequestNotificationRuntimePermission = remember(
        context,
        hasOsNotificationPermission,
        hasPromptedNotificationPermission,
        permissionCheckRevision,
    ) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || hasOsNotificationPermission) {
            false
        } else {
            val activity = context.findActivity()
            !hasPromptedNotificationPermission ||
                (activity != null &&
                    ActivityCompat.shouldShowRequestPermissionRationale(
                        activity,
                        Manifest.permission.POST_NOTIFICATIONS,
                    ))
        }
    }
    val openAppNotificationSettings: () -> Unit = {
        val appSettingsIntent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
            putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
        }
        runCatching { notificationSettings.launch(appSettingsIntent) }
    }
    val requestNotificationPermissionOrOpenSettings: () -> Unit = {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && canRequestNotificationRuntimePermission) {
            MainActivity.markNotificationPermissionPrompted(context)
            hasPromptedNotificationPermission = true
            notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        } else {
            openAppNotificationSettings()
        }
    }
    val notifications = remember(context) { context.getSystemService(NotificationManager::class.java) }
    val appAlertsEnabled = remember(notifications, permissionCheckRevision) {
        notifications?.areNotificationsEnabled() == true
    }
    val channelBlocked = remember(notifications, permissionCheckRevision) {
        notifications?.getNotificationChannel(ShareNotificationManager.CHANNEL_ID)?.importance ==
            NotificationManager.IMPORTANCE_NONE
    }
    val openChannelSettings: () -> Unit = {
        ShareNotificationManager.ensureChannel(context)
        val intent = Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).apply {
            putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
            putExtra(Settings.EXTRA_CHANNEL_ID, ShareNotificationManager.CHANNEL_ID)
        }
        runCatching { notificationSettings.launch(intent) }.onFailure { openAppNotificationSettings() }
    }
    // Opened for one switch, Back leaves the settings again.
    var stack by rememberSaveable(state.settingsAtOneStar) {
        mutableStateOf(listOf(if (state.settingsAtOneStar) SettingsPage.Library else SettingsPage.Home))
    }
    val page = stack.last()
    val pages = rememberSaveableStateHolder()
    val open: (SettingsPage) -> Unit = { stack = stack + it }
    val back: () -> Unit = {
        if (stack.size == 1) onDismiss() else stack = stack.dropLast(1)
    }
    val volumeMode = ReplayGainMode.fromStorageKey(state.config.replayGainMode)
    val storageFull = state.pinningTargets.values.any { it.storageLimitReached } ||
        state.cacheStats?.let { it.totalAudioBytes > it.maxAudioBytes } == true
    val timingAvailable = state.lrclibWordTiming != null || state.wordTimingProblem != null
    val historyAvailable = history.supported || history.loading || history.failed || state.config.offlineOnly
    val historySummary = stringResource(
        when {
            history.loading -> R.string.android_settings_loading_pref
            history.saving -> R.string.android_settings_saving
            history.failed -> R.string.android_settings_history_failed
            !history.supported && state.config.offlineOnly -> R.string.android_settings_history_offline
            !history.supported -> R.string.settings_history_unsupported
            history.enabled -> R.string.android_settings_history_on
            else -> R.string.android_settings_history_off
        },
    )
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        properties = ModalBottomSheetProperties(shouldDismissOnBackPress = false),
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        val presses = rememberPagePresses()
        // It lies in a window of its own, so the page does not hear a tap on it.
        FloatingNotice(notice, below = null, onDismissNotice, onTap = presses::pressed)
        BackHandler(onBack = back)
        SheetUnderOneStarNotice(
            notice = state.undoNotice,
            onUndo = onUndo,
            linked = !state.settingsAtOneStar,
            modifier = presses.listener,
        ) {
            val title = stringResource(page.title)
            Column(
                modifier = Modifier.fillMaxWidth().semantics { paneTitle = title },
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (stack.size > 1) {
                        val parent = stringResource(stack[stack.lastIndex - 1].title)
                        IconButton(onClick = back) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.android_search_back_to_name, parent))
                        }
                    } else {
                        Spacer(Modifier.width(12.dp))
                    }
                    Text(title, Modifier.weight(1f).semantics { heading() }, style = type.titleLg, color = colors.textPrimary)
                    IconButton(onClick = onDismiss) {
                        Icon(Icons.Filled.Close, stringResource(R.string.android_common_close))
                    }
                }
                pages.SaveableStateProvider(page.name) {
                    val scroll = rememberScrollState()
                    var pane by remember { mutableStateOf<LayoutCoordinates?>(null) }
                    var oneStarRow by remember { mutableStateOf<LayoutCoordinates?>(null) }
                    if (state.settingsAtOneStar && page == SettingsPage.Library) {
                        // Where the row was put in the middle. From anywhere else the listener has moved on.
                        var placed by rememberSaveable { mutableStateOf<Int?>(null) }
                        LaunchedEffect(oneStarRow != null, scroll.maxValue) {
                            if (placed != null && placed != scroll.value) return@LaunchedEffect
                            val row = oneStarRow?.takeIf { it.isAttached } ?: return@LaunchedEffect
                            val view = pane?.takeIf { it.isAttached } ?: return@LaunchedEffect
                            val off = view.localBoundingBoxOf(row, clipBounds = false).center.y - view.size.height / 2f
                            scroll.scrollBy(off)
                            placed = scroll.value
                        }
                    }
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .onGloballyPositioned { pane = it }
                            .verticalScroll(scroll)
                            .padding(horizontal = 20.dp)
                            .padding(top = 12.dp, bottom = 32.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        when (page) {
                            SettingsPage.Home -> SettingsHome(historyAvailable, storageFull, timingAvailable, open)
                            SettingsPage.General -> {
                                PlaybackSettings(
                                    mode = volumeMode,
                                    remembered = ReplayGainMode.fromStorageKey(state.config.lastEnabledReplayGainMode),
                                    playback = state.playback,
                                    volumeSwitch = { VolumeSwitch(state, onSelectReplayGainMode) },
                                    onOpenVolume = { open(SettingsPage.Volume) },
                                    onToggleContinue = onToggleEndlessEnabled,
                                    onSelectVariety = onSelectEndlessFeel,
                                    onOpenQueue = { open(SettingsPage.Queue) },
                                    onRetry = onRetryEndless,
                                    onResolve = onResolveEndless,
                                )
                                HorizontalDivider(color = colors.borderSubtle)
                                Appearance(state, onToggleOled, onSelectLocale)
                                HorizontalDivider(color = colors.borderSubtle)
                                NotificationSettings(
                                    loaded = state.shareNotificationPreferenceLoaded,
                                    enabled = state.shareNotificationsEnabled,
                                    block = when {
                                        hasOsNotificationPermission && appAlertsEnabled ->
                                            if (channelBlocked) AlertBlock.CHANNEL else AlertBlock.NONE
                                        canRequestNotificationRuntimePermission -> AlertBlock.NOT_ASKED
                                        else -> AlertBlock.APP
                                    },
                                    requestPermission = if (channelBlocked && appAlertsEnabled) {
                                        openChannelSettings
                                    } else {
                                        requestNotificationPermissionOrOpenSettings
                                    },
                                    onToggle = onToggleShareNotifications,
                                    openChannel = openChannelSettings,
                                    restoreFocus = restoreNotificationFocus,
                                    onFocusRestored = { restoreNotificationFocus = false },
                                )
                                HorizontalDivider(color = colors.borderSubtle)
                                CarControls(state.config.librarySecondaryAction, onSelectAutoSecondaryAction)
                            }
                            SettingsPage.Library -> {
                                SettingsLinkRow(
                                    title = stringResource(R.string.android_settings_downloads),
                                    summary = storageSummary(state, compact = true),
                                    onClick = { open(SettingsPage.Downloads) },
                                )
                                if (storageFull) StorageWarning()
                                HorizontalDivider(color = colors.borderSubtle)
                                AccountSharing(state, onToggleAcceptShares, onRetryLibraryPreferences, onOpenShareHistory) {
                                    OneStarSetting(
                                        ui = state.oneStar,
                                        offline = state.config.offlineOnly,
                                        presses = presses,
                                        onChange = onChangeOneStar,
                                        onRetry = onRetryOneStar,
                                        highlight = state.settingsAtOneStar,
                                        modifier = Modifier.onGloballyPositioned { oneStarRow = it },
                                    )
                                }
                                if (timingAvailable) {
                                    HorizontalDivider(color = colors.borderSubtle)
                                    WordTiming(state, onToggleWordTiming, onRetryLibraryPreferences)
                                }
                                HorizontalDivider(color = colors.borderSubtle)
                                SyncSettings(state, onTriggerSync, onDrainOutbox, onRetryFailedOutbox)
                            }
                            SettingsPage.Downloads -> {
                                StorageLimit(state, storageFull, onSelectCacheQuota, onClearUnpinnedCache)
                                HorizontalDivider(color = colors.borderSubtle)
                                DownloadQuality(state, onSelectQualityProfile)
                                HorizontalDivider(color = colors.borderSubtle)
                                AutomaticDownloads(
                                    state, onToggleAutoPinDriveMix, onToggleAutoPinStarred,
                                    onToggleAutoPinWeeklyRadar, onToggleAutoPinActiveSeasonal, onToggleWifiOnlyAutoCache,
                                )
                                HorizontalDivider(color = colors.borderSubtle)
                                DownloadLocation(
                                    state.config.downloadTreeUri, permissionCheckRevision, onSelectDownloadFolder,
                                    onPick = { folderPicker.launch(it) },
                                    restoreFocus = restoreFolderFocus,
                                    onFocusRestored = { restoreFolderFocus = false },
                                )
                            }
                            SettingsPage.Discovery -> {
                                discoveryMixSettings()
                                HorizontalDivider(color = colors.borderSubtle)
                                SettingsLinkRow(
                                    title = stringResource(R.string.android_discover_taste_weather),
                                    onClick = onOpenTasteAndWeather,
                                )
                                if (historyAvailable) {
                                    SettingsLinkRow(
                                        title = stringResource(R.string.settings_history_title),
                                        summary = historySummary,
                                        onClick = { open(SettingsPage.History) },
                                    )
                                }
                            }
                            SettingsPage.Account ->
                                AccountSettings(state, onOpenChangePassword, onOpenLinkDevice, askToDisconnect)
                            SettingsPage.Advanced -> AdvancedSettings(state, history, historySummary, open, onToggleFollowPlayingDevice)
                            SettingsPage.History -> ListeningHistory(history, state.config.offlineOnly, onChangeHistory, onRetryHistory)
                            SettingsPage.Volume -> {
                                ScopeHeading(R.string.settings_scope_device)
                                VolumeSettings(state, onSelectReplayGainMode, onChangeReplayGainPreampDb)
                            }
                            SettingsPage.Queue -> {
                                ScopeHeading(R.string.settings_scope_account)
                                EndlessSettings(state, onRetryEndless, onResolveEndless) {
                                    QueueSettings(
                                        state, onChangeEndlessBatchSize, onChangeEndlessTriggerRemaining,
                                        onToggleEndlessIncludeDiscovery, onResetEndlessTiming,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (showDisconnectConfirm) {
        AlertDialog(
            onDismissRequest = { showDisconnectConfirm = false },
            containerColor = colors.surfaceHigh,
            titleContentColor = colors.textPrimary,
            textContentColor = colors.textSecondary,
            title = {
                Text(
                    text = stringResource(R.string.android_settings_disconnect_q),
                    style = type.titleMd,
                    color = colors.textPrimary,
                )
            },
            text = {
                Text(
                    text = stringResource(R.string.android_settings_disconnect_body),
                    modifier = Modifier.verticalScroll(rememberScrollState()),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            },
            confirmButton = {
                Button(
                    onClick = {
                        showDisconnectConfirm = false
                        onSignOut()
                    },
                    shape = SoulbeetShapes.full,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.crimsonSolid,
                        contentColor = colors.textPrimary,
                    ),
                ) {
                    Text(stringResource(R.string.android_settings_disconnect_btn), style = type.bodySm)
                }
            },
            dismissButton = {
                TextButton(onClick = { showDisconnectConfirm = false }) {
                    Text(stringResource(R.string.android_common_cancel), style = type.bodySm, color = colors.textSecondary)
                }
            },
        )
    }

    if (state.showChangePasswordDialog) {
        ChangePasswordDialog(
            inFlight = state.passwordChangeInFlight,
            serverError = state.passwordChangeError,
            onDismiss = onDismissChangePassword,
            onSubmit = onSubmitChangePassword,
        )
    }
}

private enum class SettingsPage(val title: Int, val icon: ImageVector) {
    Home(R.string.android_settings_title, Icons.Filled.Settings),
    General(R.string.settings_tab_general, Icons.Filled.Tune),
    Library(R.string.settings_tab_library, Icons.Filled.LibraryMusic),
    Discovery(R.string.settings_tab_discovery, Icons.Filled.Explore),
    Account(R.string.settings_tab_account, Icons.Filled.AccountCircle),
    Advanced(R.string.settings_tab_advanced, Icons.Filled.Settings),
    Downloads(R.string.android_settings_downloads, Icons.Filled.Storage),
    History(R.string.settings_history_title, Icons.Filled.History),
    Volume(R.string.settings_advanced_volume, Icons.AutoMirrored.Filled.VolumeUp),
    Queue(R.string.settings_advanced_queue, DecisionIcons.ListMusic),
}

@Composable
private fun SettingsHome(
    historyAvailable: Boolean,
    storageFull: Boolean,
    timingAvailable: Boolean,
    open: (SettingsPage) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    var query by rememberSaveable { mutableStateOf("") }
    BackHandler(enabled = query.isNotEmpty()) { query = "" }
    OutlinedTextField(
        value = query,
        onValueChange = { query = it },
        singleLine = true,
        placeholder = { Text(stringResource(R.string.android_settings_search)) },
        leadingIcon = { Icon(Icons.Filled.Search, null) },
        trailingIcon = if (query.isEmpty()) null else {
            { IconButton(onClick = { query = "" }) { Icon(Icons.Filled.Close, stringResource(R.string.android_search_clear_cd)) } }
        },
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = colors.textSecondary,
            unfocusedBorderColor = colors.borderDefault,
            focusedTextColor = colors.textPrimary,
            unfocusedTextColor = colors.textPrimary,
            focusedPlaceholderColor = colors.textSecondary,
            unfocusedPlaceholderColor = colors.textSecondary,
            cursorColor = colors.textPrimary,
        ),
        shape = SoulbeetShapes.md,
        modifier = Modifier.fillMaxWidth(),
    )
    val search = query.trim()
    val entries = listOf(
        SettingsPage.General to listOf(
            R.string.android_settings_general_summary, R.string.settings_language_label,
            R.string.android_settings_oled_title, R.string.android_settings_share_notifs,
            R.string.android_settings_notif_sound, R.string.android_settings_auto_controls,
            R.string.android_settings_endless_title, R.string.android_settings_endless_feel,
        ),
        SettingsPage.Library to buildList {
            add(R.string.android_settings_library_summary)
            add(R.string.android_settings_accept_shares)
            add(R.string.settings_sharing_auto_delete_title)
            add(R.string.android_settings_share_history)
            if (timingAvailable) {
                add(R.string.android_player_lyrics)
                add(R.string.settings_lyrics_word_timing)
                add(R.string.settings_lyrics_word_timing_desc)
            }
            add(R.string.android_settings_sync_title)
        },
        SettingsPage.Discovery to listOf(
            R.string.android_settings_discovery_summary, R.string.android_discover_taste_weather,
            R.string.settings_advanced_mixes, R.string.settings_discovery_seasonal_title,
            R.string.settings_discovery_skip_live_title, R.string.settings_discovery_track_count_label,
            R.string.settings_discovery_playlist_name_label, R.string.settings_discovery_expires_after_label,
            R.string.android_discover_profile_comfort_zone, R.string.android_discover_profile_deep_cuts,
            R.string.android_discover_profile_fresh_picks,
        ),
        SettingsPage.Account to listOf(
            R.string.android_settings_account_summary, R.string.android_settings_change_password,
            R.string.settings_link_device_title, R.string.android_settings_disconnect_server,
        ),
        SettingsPage.Advanced to listOf(R.string.android_settings_advanced_summary, R.string.android_settings_follow_devices),
        SettingsPage.Downloads to listOf(
            R.string.android_settings_offline_cache, R.string.android_settings_quality_title,
            R.string.android_settings_download_location, R.string.android_settings_auto_download,
            R.string.android_settings_autopin_wifi, R.string.android_settings_clear_unpinned,
            R.string.android_settings_autopin_drive, R.string.android_settings_autopin_starred,
            R.string.android_settings_autopin_radar, R.string.android_settings_autopin_seasonal,
        ),
        SettingsPage.History to listOf(R.string.settings_history_previews),
        SettingsPage.Volume to listOf(R.string.android_settings_volume_switch, R.string.android_settings_preamp_gain),
        SettingsPage.Queue to listOf(
            R.string.android_settings_endless_include_disc, R.string.android_settings_endless_batch,
            R.string.android_settings_endless_threshold,
        ),
    )
    var found = false
    val resources = LocalContext.current.resources
    val visible = if (search.isEmpty()) entries.takeWhile { it.first != SettingsPage.Downloads } else entries.asReversed()
    for ((page, labels) in visible) {
        if (!historyAvailable && page == SettingsPage.History) continue
        val match = labels.firstOrNull {
            it != R.string.android_settings_advanced_summary && resources.getString(it).contains(search, ignoreCase = true)
        }
        val alias = when (page) {
            SettingsPage.History -> "scrobble"
            SettingsPage.Volume -> "replaygain"
            SettingsPage.Queue -> "endless"
            else -> ""
        }
        if (match == null && !stringResource(page.title).contains(search, true) && !alias.contains(search, true)) continue
        val summary = when {
            page == SettingsPage.Library && storageFull -> R.string.android_settings_storage_full
            search.isNotEmpty() && match != null -> match
            page == SettingsPage.Advanced && !historyAvailable -> R.string.settings_advanced_queue
            else -> labels.first()
        }
        SettingLink(page, stringResource(summary), open)
        found = true
    }
    if (!found) SettingsDetail(stringResource(R.string.android_settings_no_matches))
}

@Composable
private fun SettingLink(page: SettingsPage, summary: String?, open: (SettingsPage) -> Unit) {
    SettingsLinkRow(stringResource(page.title), summary, page.icon, { open(page) })
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SettingsLinkRow(
    title: String,
    summary: String? = null,
    icon: ImageVector? = null,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        onClick = onClick,
        enabled = enabled,
        color = if (icon != null) colors.surface else Color.Transparent,
        // Round corners would cut words that start at the edge.
        shape = if (icon != null) SoulbeetShapes.md else RectangleShape,
        border = if (icon != null) BorderStroke(1.dp, colors.borderSubtle) else null,
        modifier = modifier.fillMaxWidth().heightIn(min = 48.dp),
    ) {
        Row(
            modifier = if (icon != null) Modifier.padding(horizontal = 12.dp, vertical = 10.dp) else Modifier,
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (icon != null) {
                Icon(icon, contentDescription = null, tint = colors.textSecondary)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(title, style = type.body, color = colors.textPrimary)
                    if (summary != null) SettingsDetail(summary)
                }
            } else {
                FlowRow(
                    modifier = Modifier.weight(1f),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(title, Modifier.padding(end = 8.dp), style = type.body, color = colors.textPrimary)
                    if (summary != null) SettingsDetail(summary)
                }
            }
            if (enabled) {
                // Without a frame the arrow, not its room, ends on the line of the rows.
                val end = if (icon != null) Modifier else Modifier.offset(x = 8.dp)
                Icon(Icons.Filled.ChevronRight, contentDescription = null, end, tint = colors.textSecondary)
            }
        }
    }
}

@Composable
internal fun SettingsHeading(label: Int) {
    Text(
        stringResource(label), modifier = Modifier.semantics { heading() },
        style = LocalSoulbeetTypography.current.body, color = LocalSoulbeetColors.current.textPrimary,
    )
}

@Composable
internal fun SettingsDetail(text: String, error: Boolean = false) {
    val colors = LocalSoulbeetColors.current
    Text(text, style = LocalSoulbeetTypography.current.bodySm, color = if (error) colors.crimsonText else colors.textSecondary)
}

@Composable
internal fun SettingsToggle(
    title: String,
    subtitle: String?,
    /** Null while it is not known. It is shown as neither on nor off then. */
    checked: Boolean?,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    /** Whatever [subtitle] can change to. The rows below stay when it does. */
    roomFor: List<String> = emptyList(),
    /** Red when on, for what can lose files. */
    danger: Boolean = false,
    /** Then the line is only as high as the switch, and a finger still gets its 48. */
    wordsBelow: Boolean = false,
    /** Under the title, beside the switch. */
    words: (@Composable () -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    Column(
        modifier = modifier.fillMaxWidth().heightIn(min = if (wordsBelow) 32.dp else 48.dp).then(
            if (checked == null) Modifier.semantics(mergeDescendants = true) {}
            else Modifier.toggleable(checked, enabled = enabled, role = Role.Switch, onValueChange = onCheckedChange),
        ),
        verticalArrangement = Arrangement.Center,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(title, style = LocalSoulbeetTypography.current.body, color = colors.textPrimary)
                words?.invoke()
            }
            if (checked == null) UnknownSwitch() else Switch(
                checked = checked,
                enabled = enabled,
                onCheckedChange = null,
                colors = settingsSwitchColors(danger),
            )
        }
        if (subtitle != null) {
            Box {
                roomFor.forEach { Box(Modifier.alpha(0f).clearAndSetSemantics {}) { SettingsDetail(it) } }
                SettingsDetail(subtitle)
            }
        }
    }
}

/** As large as a switch, with the knob in the middle. */
@Composable
private fun UnknownSwitch() {
    val colors = LocalSoulbeetColors.current
    Box(
        modifier = Modifier.size(width = 52.dp, height = 32.dp).alpha(0.5f)
            .border(2.dp, colors.textMuted, SoulbeetShapes.full),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(16.dp).background(colors.textMuted, SoulbeetShapes.full))
    }
}

@Composable
internal fun settingsSwitchColors(danger: Boolean = false) = with(LocalSoulbeetColors.current) {
    SwitchDefaults.colors(
        checkedThumbColor = if (danger) textPrimary else leafInk,
        checkedTrackColor = if (danger) crimsonSolid else leafSolid,
        uncheckedThumbColor = textMuted,
        uncheckedTrackColor = surfaceLow,
    )
}

@Composable
private fun AdvancedSettings(
    state: AppUiState,
    history: DiscoveryHistoryState,
    historySummary: String,
    open: (SettingsPage) -> Unit,
    onToggleFollowPlayingDevice: (Boolean) -> Unit,
) {
    var changedOnly by rememberSaveable { mutableStateOf(false) }
    val pb = state.playback
    val mode = ReplayGainMode.fromStorageKey(state.config.replayGainMode)
    val volumeChanged = mode != ReplayGainMode.TRACK || state.config.replayGainPreampDb != 0f
    val queueChanged = pb.endlessSync != FfiEndlessSync.LOADING && pb.endlessSync != FfiEndlessSync.UNAVAILABLE &&
        (pb.endlessIncludeDiscovery || pb.endlessBatchSize != DEFAULT_ENDLESS_BATCH_SIZE ||
            pb.endlessTriggerRemaining != DEFAULT_ENDLESS_TRIGGER_REMAINING)
    val historyChanged = history.supported && history.enabled && !history.loading && !history.failed
    SettingsToggle(stringResource(R.string.settings_advanced_changed), null, changedOnly, { changedOnly = it })
    if (historyChanged || (!changedOnly && (history.supported || history.loading || history.failed || state.config.offlineOnly))) {
        SettingLink(SettingsPage.History, historySummary, open)
    }
    if (!changedOnly || volumeChanged) SettingLink(SettingsPage.Volume, mode.localizedLabel(), open)
    if (!changedOnly || queueChanged) SettingLink(SettingsPage.Queue, queueSummary(state), open)
    val follow = state.config.followPlayingDevice
    if (!changedOnly || follow) {
        SettingsToggle(
            stringResource(R.string.android_settings_follow_devices),
            stringResource(R.string.android_settings_follow_devices_sub),
            follow,
            onToggleFollowPlayingDevice,
        )
    } else if (!volumeChanged && !queueChanged && !historyChanged) {
        SettingsDetail(stringResource(R.string.android_settings_no_changes))
    }
}

@Composable
internal fun ListeningHistory(
    history: DiscoveryHistoryState,
    offline: Boolean,
    onChange: (Boolean) -> Unit,
    onRetry: () -> Unit,
) {
    when {
        history.loading -> SettingsDetail(stringResource(R.string.android_settings_loading_pref))
        !history.supported && !history.failed -> SettingsDetail(
            stringResource(if (offline) R.string.android_settings_history_offline else R.string.settings_history_unsupported),
        )
        history.supported -> {
            SettingsToggle(
                title = stringResource(R.string.android_settings_endless_include_disc),
                subtitle = stringResource(R.string.settings_history_detail),
                checked = history.enabled,
                onCheckedChange = onChange,
                enabled = !offline && !history.saving && !history.failed,
            )
            SettingsDetail(stringResource(R.string.android_settings_history_sharing))
            if (offline) SettingsDetail(stringResource(R.string.android_settings_history_offline))
            if (history.saving) SettingsDetail(stringResource(R.string.android_settings_saving))
        }
    }
    if (history.failed) {
        SettingsDetail(stringResource(R.string.android_settings_history_failed), error = true)
        if (!offline) SettingsButton(R.string.android_common_retry, onRetry)
    }
}

@Composable
internal fun SettingsButton(label: Int, onClick: () -> Unit) {
    SettingsButton(label, enabled = true, onClick = onClick)
}

@Composable
private fun SettingsButton(label: Int, enabled: Boolean, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        border = BorderStroke(1.dp, colors.borderDefault),
    ) {
        Text(
            stringResource(label),
            style = LocalSoulbeetTypography.current.bodySm,
            color = if (enabled) colors.textPrimary else colors.textMuted,
        )
    }
}

@Composable
private fun ConfirmSettings(
    title: Int,
    detail: String,
    confirm: Int,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = colors.surfaceHigh,
        title = { Text(stringResource(title), style = type.titleMd, color = colors.textPrimary) },
        text = { Text(detail, Modifier.verticalScroll(rememberScrollState()), style = type.bodySm, color = colors.textSecondary) },
        confirmButton = {
            Button(
                onClick = {
                    onDismiss()
                    onConfirm()
                },
                colors = ButtonDefaults.buttonColors(containerColor = colors.leafSolid, contentColor = colors.leafInk),
            ) {
                Text(stringResource(confirm), style = type.bodySm)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.android_common_cancel), style = type.bodySm, color = colors.textSecondary)
            }
        },
    )
}

@Composable
internal fun VolumeSwitch(state: AppUiState, onSelect: (String) -> Unit) {
    SettingsToggle(
        title = stringResource(R.string.android_settings_volume_switch),
        subtitle = null,
        checked = ReplayGainMode.fromStorageKey(state.config.replayGainMode) != ReplayGainMode.OFF,
        onCheckedChange = { enabled ->
            onSelect(if (enabled) state.config.lastEnabledReplayGainMode else ReplayGainMode.OFF.storageKey)
        },
        // Its link stands close under it.
        wordsBelow = true,
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun VolumeSettings(state: AppUiState, onSelect: (String) -> Unit, onAdjust: (Float) -> Unit) {
    val mode = ReplayGainMode.fromStorageKey(state.config.replayGainMode)
    val adjustment = ReplayGainCalculator.sanitizePreampDb(state.config.replayGainPreampDb)
    SettingsHeading(R.string.android_settings_replaygain_title)
    FlowRow(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        ReplayGainMode.entries.forEach { method ->
            SegmentedOptionChip(
                label = method.localizedLabel(),
                selected = mode == method,
                onClick = { onSelect(method.storageKey) },
                horizontalPadding = 12.dp,
                modifier = Modifier.widthIn(min = 72.dp),
            )
        }
    }
    SettingsDetail(mode.localizedDescription())
    HorizontalDivider(color = LocalSoulbeetColors.current.borderSubtle)
    SettingsSlider(
        label = stringResource(R.string.android_settings_preamp_gain),
        value = adjustment,
        range = ReplayGainCalculator.MIN_PREAMP_DB..ReplayGainCalculator.MAX_PREAMP_DB,
        steps = 23,
        enabled = mode != ReplayGainMode.OFF,
        display = { String.format(Locale.getDefault(), "%+.1f dB", it) },
        onCommit = onAdjust,
    )
    if (mode != ReplayGainMode.TRACK || adjustment != 0f) {
        var confirm by rememberSaveable(mode, adjustment) { mutableStateOf(false) }
        SettingsButton(R.string.settings_advanced_reset) { confirm = true }
        if (confirm) {
            ConfirmSettings(
                R.string.android_settings_volume_reset,
                listOf(
                    stringResource(R.string.android_settings_replaygain_title) + " · " + ReplayGainMode.TRACK.localizedLabel(),
                    stringResource(R.string.android_settings_preamp_gain) + " · 0 dB",
                ).joinToString("\n"),
                R.string.android_common_save,
                onDismiss = { confirm = false },
                onConfirm = {
                    if (mode != ReplayGainMode.TRACK) onSelect(ReplayGainMode.TRACK.storageKey)
                    if (adjustment != 0f) onAdjust(0f)
                },
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SettingsSlider(
    label: String,
    value: Float,
    range: ClosedFloatingPointRange<Float>,
    steps: Int,
    enabled: Boolean,
    display: @Composable (Float) -> String,
    onCommit: (Float) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var pending by remember(value, enabled) { mutableStateOf<Float?>(null) }
    val shown = pending ?: value
    val formatted = display(shown)
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(label, Modifier.padding(end = 8.dp), style = type.body, color = colors.textPrimary)
            SettingsDetail(formatted)
        }
        Slider(
            modifier = Modifier.semantics {
                contentDescription = label
                stateDescription = formatted
            },
            value = shown,
            onValueChange = { raw ->
                val step = (range.endInclusive - range.start) / (steps + 1)
                pending = range.start + ((raw - range.start) / step).roundToInt() * step
            },
            onValueChangeFinished = {
                pending?.takeIf { it != value }?.let(onCommit)
                pending = null
            },
            valueRange = range,
            steps = steps,
            enabled = enabled,
            colors = SliderDefaults.colors(
                thumbColor = colors.textPrimary,
                activeTrackColor = colors.textSecondary,
                activeTickColor = colors.surfaceHigh,
                inactiveTrackColor = colors.surface,
                inactiveTickColor = colors.textMuted,
            ),
        )
    }
}

@Composable
private fun queueSummary(state: AppUiState): String {
    val pb = state.playback
    if (pb.endlessSync == FfiEndlessSync.LOADING) return stringResource(R.string.android_settings_loading_pref)
    if (pb.endlessSync == FfiEndlessSync.UNAVAILABLE) return stringResource(R.string.android_settings_endless_unavailable)
    return stringResource(
        R.string.settings_queue_summary,
        pb.endlessBatchSize.toString(),
        pb.endlessTriggerRemaining.toString(),
    )
}

@Composable
private fun EndlessSettings(
    state: AppUiState,
    onRetry: () -> Unit,
    onResolve: (Boolean) -> Unit,
    content: @Composable () -> Unit,
) {
    val sync = state.playback.endlessSync
    when (sync) {
        FfiEndlessSync.CURRENT -> Unit
        FfiEndlessSync.LOADING -> SettingsDetail(stringResource(R.string.android_settings_loading_pref))
        FfiEndlessSync.OFFLINE -> SettingsDetail(stringResource(R.string.android_settings_endless_offline))
        FfiEndlessSync.FAILED, FfiEndlessSync.UNAVAILABLE -> {
            SettingsDetail(
                stringResource(
                    if (sync == FfiEndlessSync.FAILED) R.string.android_settings_endless_failed
                    else R.string.android_settings_endless_unavailable,
                ),
                error = true,
            )
            SettingsButton(R.string.android_common_retry, onRetry)
        }
        FfiEndlessSync.CONFLICT -> {
            SettingsDetail(stringResource(R.string.android_settings_endless_conflict), error = true)
            SettingsButton(R.string.android_settings_endless_keep_local) { onResolve(true) }
            SettingsButton(R.string.android_settings_endless_use_server) { onResolve(false) }
        }
    }
    if (sync != FfiEndlessSync.UNAVAILABLE && sync != FfiEndlessSync.LOADING) content()
}

@Composable
internal fun QueueSettings(
    state: AppUiState,
    onBatchSize: (Int) -> Unit,
    onRemaining: (Int) -> Unit,
    onPreviews: (Boolean) -> Unit,
    onResetTiming: () -> Unit,
) {
    val pb = state.playback
    SettingsSlider(
        label = stringResource(R.string.android_settings_endless_batch),
        value = pb.endlessBatchSize.toFloat(),
        range = MIN_ENDLESS_BATCH_SIZE.toFloat()..MAX_ENDLESS_BATCH_SIZE.toFloat(),
        steps = MAX_ENDLESS_BATCH_SIZE - MIN_ENDLESS_BATCH_SIZE - 1,
        enabled = pb.endlessEnabled,
        display = { pluralStringResource(R.plurals.android_plural_tracks, it.roundToInt(), it.roundToInt()) },
        onCommit = { onBatchSize(it.roundToInt()) },
    )
    SettingsSlider(
        label = stringResource(R.string.android_settings_endless_threshold),
        value = pb.endlessTriggerRemaining.toFloat(),
        range = MIN_ENDLESS_TRIGGER_REMAINING.toFloat()..MAX_ENDLESS_TRIGGER_REMAINING.toFloat(),
        steps = MAX_ENDLESS_TRIGGER_REMAINING - MIN_ENDLESS_TRIGGER_REMAINING - 1,
        enabled = pb.endlessEnabled,
        display = { pluralStringResource(R.plurals.android_plural_remaining, it.roundToInt(), it.roundToInt()) },
        onCommit = { onRemaining(it.roundToInt()) },
    )
    SettingsToggle(
        stringResource(R.string.android_settings_endless_include_disc),
        stringResource(R.string.android_settings_endless_include_disc_sub),
        pb.endlessIncludeDiscovery, onPreviews,
    )
    if (pb.endlessBatchSize != DEFAULT_ENDLESS_BATCH_SIZE || pb.endlessTriggerRemaining != DEFAULT_ENDLESS_TRIGGER_REMAINING) {
        var confirm by rememberSaveable(pb.endlessBatchSize, pb.endlessTriggerRemaining) { mutableStateOf(false) }
        SettingsButton(R.string.settings_advanced_reset) { confirm = true }
        if (confirm) {
            ConfirmSettings(
                R.string.android_settings_queue_reset,
                listOf(
                    stringResource(R.string.android_settings_endless_batch) + " · " + DEFAULT_ENDLESS_BATCH_SIZE,
                    stringResource(R.string.android_settings_endless_threshold) + " · " + DEFAULT_ENDLESS_TRIGGER_REMAINING,
                ).joinToString("\n"),
                R.string.android_common_save,
                onDismiss = { confirm = false },
                onConfirm = onResetTiming,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun Appearance(state: AppUiState, onToggleOled: (Boolean) -> Unit, onSelectLocale: (String?) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        val selectedLocale = state.config.localePreference?.trim()?.takeIf { it.isNotEmpty() }
        val autoLabel = stringResource(R.string.settings_language_auto)
        val languageOptions = listOf(
            null to autoLabel,
            "en" to "English",
            "fr" to "Français",
            "de" to "Deutsch",
            "es" to "Español",
            "ru" to "Русский",
        )

        SettingsHeading(R.string.settings_language_label)
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            languageOptions.forEach { (tag, label) ->
                SegmentedOptionChip(
                    label = label,
                    selected = selectedLocale == tag,
                    onClick = { onSelectLocale(tag) },
                    horizontalPadding = 12.dp,
                    modifier = Modifier.widthIn(min = 72.dp),
                )
            }
        }
    }
    SettingsToggle(
        stringResource(R.string.android_settings_oled_title),
        null,
        state.config.oledMode, onToggleOled,
    )
}

/** What keeps Android from showing an alert. */
internal enum class AlertBlock { NONE, NOT_ASKED, APP, CHANNEL }

@Composable
internal fun NotificationSettings(
    loaded: Boolean,
    enabled: Boolean,
    block: AlertBlock,
    /** Asks for the permission, or opens the settings that hold it back. */
    requestPermission: () -> Unit,
    onToggle: (Boolean) -> Unit,
    openChannel: () -> Unit,
    restoreFocus: Boolean,
    onFocusRestored: () -> Unit,
) {
    if (!loaded) {
        SettingsHeading(R.string.android_settings_share_notifs)
        SettingsDetail(stringResource(R.string.android_settings_loading_pref))
        return
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(restoreFocus) {
        if (restoreFocus) {
            focus.requestFocusIfPresent()
            onFocusRestored()
        }
    }
    val isHeldBack = block == AlertBlock.APP || block == AlertBlock.CHANNEL
    val details = listOf(
        R.string.android_settings_share_notifs_sub,
        R.string.android_settings_notif_perm_blocked,
        R.string.android_settings_notif_channel_blocked,
    ).map { stringResource(it) }
    SettingsToggle(
        title = stringResource(R.string.android_settings_share_notifs),
        subtitle = when (block) {
            AlertBlock.NONE, AlertBlock.NOT_ASKED -> details[0]
            AlertBlock.APP -> details[1]
            AlertBlock.CHANNEL -> details[2]
        },
        checked = enabled && block == AlertBlock.NONE,
        onCheckedChange = {
            if (enabled != it) onToggle(it)
            if (it && block != AlertBlock.NONE) requestPermission()
        },
        modifier = Modifier.focusRequester(focus),
        roomFor = details,
    )
    // One row for both, so the rows below stay when the listener comes back from Android's settings.
    SettingsLinkRow(
        title = stringResource(
            if (isHeldBack) R.string.android_settings_open_android_settings else R.string.android_settings_notif_sound,
        ),
        onClick = if (isHeldBack) requestPermission else openChannel,
    )
}

@Composable
internal fun CarControls(action: LibrarySecondaryAction, onSelect: (LibrarySecondaryAction) -> Unit) {
    SettingsHeading(R.string.android_settings_auto_controls)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SettingsAutoSecondaryActionChips(selectedAction = action, onSelectAction = onSelect)
        CarButtonWords(oneStar = action == LibrarySecondaryAction.DISLIKE_SKIP)
    }
}

@Composable
private fun AccountSettings(
    state: AppUiState,
    onOpenChangePassword: () -> Unit,
    onOpenLinkDevice: () -> Unit,
    onDisconnect: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val username = state.config.username.ifBlank { stringResource(R.string.android_settings_connected_account) }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            text = username,
            style = type.titleMd,
            color = colors.textPrimary,
        )
        SettingsDetail(state.config.serverUrl)
    }
    val offline = state.config.offlineOnly
    if (!offline) SettingsButton(R.string.android_settings_change_password, onOpenChangePassword)
    SettingsLinkRow(
        title = stringResource(R.string.settings_link_device_title),
        summary = if (offline) {
            stringResource(R.string.settings_desktop_offline)
        } else {
            stringResource(R.string.settings_link_device_row_desc, username)
        },
        onClick = onOpenLinkDevice,
        enabled = !offline,
    )
    OutlinedButton(
        onClick = onDisconnect,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp),
    ) {
        Icon(
            imageVector = Icons.AutoMirrored.Filled.Logout,
            contentDescription = null,
            tint = colors.crimsonText,
            modifier = Modifier.size(18.dp),
        )
        Spacer(Modifier.width(8.dp))
        Text(stringResource(R.string.android_settings_disconnect_server), style = type.bodySm, color = colors.crimsonText)
    }
}

@Composable
private fun AccountSharing(
    state: AppUiState,
    onToggle: (Boolean) -> Unit,
    onRetry: () -> Unit,
    onHistory: () -> Unit,
    oneStar: @Composable () -> Unit,
) {
    val offline = state.config.offlineOnly
    val accepts = state.acceptShares
    val error = state.libraryPreferencesError
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        SettingsToggle(
            title = stringResource(R.string.android_settings_accept_shares),
            subtitle = null,
            checked = accepts,
            onCheckedChange = onToggle,
            enabled = !offline && !state.libraryPreferencesLoading && !state.wordTimingSaving && error == null,
            wordsBelow = true,
        )
        InPlaceOf(
            sentence = stringResource(R.string.android_settings_accept_shares_sub),
            status = when {
                offline -> ({ SettingsDetail(stringResource(R.string.android_settings_accept_shares_offline)) })
                state.acceptSharesSaving -> ({ SettingStatus(saving = true) })
                error != null -> ({ SettingStatus(error, onRetry = onRetry) })
                accepts == null -> ({ SettingsDetail(stringResource(R.string.android_settings_loading_pref)) })
                else -> null
            },
        )
    }
    oneStar()
    SettingsLinkRow(
        title = stringResource(R.string.android_settings_share_history),
        onClick = onHistory,
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun WordTiming(
    state: AppUiState,
    onToggle: (Boolean) -> Unit,
    onRetry: () -> Unit,
) {
    val offline = state.config.offlineOnly
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        SettingsHeading(R.string.android_player_lyrics)
        ScopeHeading(R.string.settings_scope_account)
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        SettingsToggle(
            title = stringResource(R.string.settings_lyrics_word_timing),
            subtitle = null,
            checked = state.lrclibWordTiming,
            onCheckedChange = onToggle,
            enabled = !offline && !state.libraryPreferencesLoading && state.libraryPreferencesError == null &&
                !state.wordTimingSaving && !state.acceptSharesSaving,
            wordsBelow = true,
        )
        InPlaceOf(
            sentence = stringResource(R.string.settings_lyrics_word_timing_desc),
            status = when {
                offline -> ({ SettingsDetail(stringResource(R.string.settings_desktop_offline)) })
                state.wordTimingSaving -> ({ SettingStatus(saving = true) })
                state.libraryPreferencesLoading -> ({ SettingsDetail(stringResource(R.string.android_settings_loading_pref)) })
                state.wordTimingProblem != null -> ({
                    SettingStatus(
                        problem = stringResource(R.string.settings_common_not_saved),
                        reason = state.wordTimingProblem.message(),
                        onRetry = onRetry,
                    )
                })
                else -> null
            },
        )
    }
}

@Composable
private fun SyncSettings(
    state: AppUiState,
    onTriggerSync: () -> Unit,
    onDrainOutbox: () -> Unit,
    onRetryFailedOutbox: () -> Unit,
) {
    val outbox = state.outboxSummary
    SettingsHeading(R.string.android_settings_sync_title)
    if (outbox == null) {
        SettingsDetail(stringResource(R.string.android_settings_loading_sync))
    } else if (outbox.pendingCount > 0uL || outbox.deadLetterCount > 0uL) {
        SettingsDetail(
            stringResource(R.string.android_settings_outbox_summary, outbox.pendingCount.toString(), outbox.deadLetterCount.toString()),
            error = outbox.deadLetterCount > 0uL,
        )
    }
    if (state.config.offlineOnly) {
        SettingsDetail(stringResource(R.string.android_common_offline_only_mode))
        return
    }
    if (state.isSyncing) {
        SettingsDetail(stringResource(R.string.android_common_syncing))
    } else {
        SettingsButton(R.string.android_settings_sync_now, onTriggerSync)
    }
    SettingsButton(R.string.android_settings_sync_changes, onDrainOutbox)
    if (outbox != null && outbox.deadLetterCount > 0uL) {
        val colors = LocalSoulbeetColors.current
        OutlinedButton(
            onClick = onRetryFailedOutbox,
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.55f)),
        ) {
            Text(
                stringResource(R.string.android_settings_retry_failed, outbox.deadLetterCount.toInt()),
                style = LocalSoulbeetTypography.current.bodySm,
                color = colors.crimsonText,
            )
        }
    }
}

@Composable
internal fun DownloadQuality(state: AppUiState, onSelectQualityProfile: (String) -> Unit) {
    val profile = state.config.qualityProfileKey
    SettingsHeading(R.string.android_settings_quality_title)
    SettingsStreamingQualityChips(profile, onSelectQualityProfile)
    val description = when (profile) {
        OfflineSyncWorker.PROFILE_LOSSLESS_FLAC -> stringResource(R.string.android_settings_quality_flac_sub)
        OfflineSyncWorker.PROFILE_CELLULAR_OPUS_160 -> stringResource(R.string.android_settings_quality_opus_sub)
        else -> {
            val current = if (state.playback.isUnmeteredNetwork) {
                R.string.android_settings_wifi_lossless
            } else {
                R.string.android_settings_cellular_opus
            }
            stringResource(R.string.android_settings_quality_auto_sub, stringResource(current))
        }
    }
    SettingsDetail(description)
}

@Composable
private fun storageSummary(state: AppUiState, compact: Boolean = false): String {
    val stats = state.cacheStats ?: return stringResource(R.string.android_settings_loading_cache)
    val budget = state.config.cacheMaxAudioBytes ?: stats.maxAudioBytes.toLong()
    val used = FormattingUtils.formatCacheBudget(stats.totalAudioBytes.toLong(), budget)
    if (compact) return used
    val count = stats.cachedTrackCount.toInt()
    val tracks = pluralStringResource(R.plurals.android_plural_tracks, count, count)
    if (stats.unpinnedAudioBytes == 0uL) return "$used · $tracks"
    return stringResource(
        R.string.android_settings_cache_summary, used, tracks, FormattingUtils.formatBytes(stats.unpinnedAudioBytes.toLong()),
    )
}

@Composable
private fun StorageWarning() {
    SettingsDetail(stringResource(R.string.android_settings_storage_full), error = true)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun StorageLimit(
    state: AppUiState,
    full: Boolean,
    onSelect: (Long) -> Unit,
    onClear: () -> Unit,
) {
    SettingsHeading(R.string.android_settings_offline_cache)
    SettingsDetail(storageSummary(state))
    state.downloadSettingsError?.let { SettingsDetail(it, error = true) }
    if (full) StorageWarning()
    val current = state.config.cacheMaxAudioBytes ?: state.cacheStats?.maxAudioBytes?.toLong() ?: return
    var pending by rememberSaveable(current) { mutableStateOf<Long?>(null) }
    FlowRow(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        for (gb in listOf(1, 2, 4, 8)) {
            val bytes = gb * 1024L * 1024L * 1024L
            SegmentedOptionChip(
                label = "$gb GB",
                selected = current == bytes,
                onClick = {
                    if (bytes < current) pending = bytes else if (bytes > current) onSelect(bytes)
                },
                horizontalPadding = 12.dp,
            )
        }
    }
    if (!full) SettingsDetail(stringResource(R.string.android_settings_limit_detail))
    SettingsButton(
        label = R.string.android_settings_clear_unpinned,
        enabled = state.cacheStats?.unpinnedAudioBytes != 0uL,
        onClick = onClear,
    )
    pending?.let { bytes ->
        ConfirmSettings(
            R.string.android_settings_lower_limit,
            FormattingUtils.formatBytes(current) + " → " + FormattingUtils.formatBytes(bytes) + "\n" +
                stringResource(R.string.android_settings_lower_detail),
            R.string.android_common_save,
            onDismiss = { pending = null },
            onConfirm = { onSelect(bytes) },
        )
    }
}

@Composable
internal fun AutomaticDownloads(
    state: AppUiState,
    onToggleAutoPinDriveMix: (Boolean) -> Unit,
    onToggleAutoPinStarred: (Boolean) -> Unit,
    onToggleAutoPinWeeklyRadar: (Boolean) -> Unit,
    onToggleAutoPinActiveSeasonal: (Boolean) -> Unit,
    onToggleWifiOnlyAutoCache: (Boolean) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    SettingsHeading(R.string.android_settings_auto_download)
    SettingsToggle(
        title = stringResource(R.string.android_settings_autopin_wifi),
        subtitle = stringResource(R.string.android_settings_autopin_wifi_sub),
        checked = state.config.wifiOnlyAutoCache,
        onCheckedChange = onToggleWifiOnlyAutoCache,
    )
    HorizontalDivider(color = colors.borderSubtle)
    SettingsToggle(
        title = stringResource(R.string.android_settings_autopin_drive),
        subtitle = null,
        checked = state.config.autoPinDriveMix,
        onCheckedChange = onToggleAutoPinDriveMix,
    )
    SettingsToggle(
        title = stringResource(R.string.android_settings_autopin_starred),
        subtitle = null,
        checked = state.config.autoPinStarred,
        onCheckedChange = onToggleAutoPinStarred,
    )
    SettingsToggle(
        title = stringResource(R.string.android_settings_autopin_radar),
        subtitle = null,
        checked = state.config.autoPinWeeklyRadar,
        onCheckedChange = onToggleAutoPinWeeklyRadar,
    )
    SettingsToggle(
        title = stringResource(R.string.android_settings_autopin_seasonal),
        subtitle = null,
        checked = state.config.autoPinActiveSeasonal,
        onCheckedChange = onToggleAutoPinActiveSeasonal,
    )
}

@Composable
private fun DownloadLocation(
    treeUri: String?,
    revision: Int,
    onSelect: (Uri?) -> Unit,
    onPick: (Uri) -> Unit,
    restoreFocus: Boolean,
    onFocusRestored: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current
    val tree = remember(treeUri) { treeUri?.let(Uri::parse) }
    var available by remember(tree) { mutableStateOf(true) }
    LaunchedEffect(tree, revision) {
        available = tree == null || withContext(Dispatchers.IO) {
            DeviceAudioStorage.canWrite(context.contentResolver, tree)
        }
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(restoreFocus) {
        if (restoreFocus) {
            focus.requestFocusIfPresent()
            onFocusRestored()
        }
    }
    val unavailable = tree != null && !available
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SettingsHeading(R.string.android_settings_download_location)
        SettingsDetail(
            text = tree?.let { DeviceAudioStorage.folderName(it) }
                ?: stringResource(R.string.android_settings_only_in_soulbeet),
            error = unavailable,
        )
        SettingsDetail(
            text = when {
                tree == null -> stringResource(R.string.android_settings_folder_hint_private)
                !available -> stringResource(R.string.android_settings_folder_hint_lost)
                else -> stringResource(R.string.android_settings_folder_hint_shared)
            },
            error = unavailable,
        )
        Column(modifier = Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(
                onClick = {
                    onPick(
                        if (tree != null && available) DocumentsContract.buildDocumentUriUsingTree(
                            tree, DocumentsContract.getTreeDocumentId(tree),
                        ) else DeviceAudioStorage.musicFolder,
                    )
                },
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.borderDefault),
                contentPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp),
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).focusRequester(focus),
            ) {
                Text(
                    text = if (tree == null || !available) {
                        stringResource(R.string.android_settings_choose_folder)
                    } else {
                        stringResource(R.string.android_settings_change_folder)
                    },
                    style = type.bodySm,
                    color = colors.textPrimary,
                    textAlign = TextAlign.Center,
                )
            }
            if (tree != null) {
                TextButton(
                    onClick = { onSelect(null) },
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
                    modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_settings_use_private_storage),
                        style = type.bodySm,
                        color = colors.textPrimary,
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }
    }
}

@Composable
private fun ChangePasswordDialog(
    inFlight: Boolean,
    serverError: String?,
    onDismiss: () -> Unit,
    onSubmit: (currentPassword: String, newPassword: String) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current
    var currentPassword by remember { mutableStateOf("") }
    var newPassword by remember { mutableStateOf("") }
    var confirmPassword by remember { mutableStateOf("") }
    var showPasswords by remember { mutableStateOf(false) }
    var validationError by remember { mutableStateOf<String?>(null) }

    val visualTransformation = if (showPasswords) {
        VisualTransformation.None
    } else {
        PasswordVisualTransformation()
    }
    val displayedError = validationError ?: serverError
    val submit = {
        when {
            currentPassword.isEmpty() -> validationError = context.getString(R.string.android_settings_pw_enter_current)
            newPassword.isEmpty() -> validationError = context.getString(R.string.android_settings_pw_enter_new)
            newPassword != confirmPassword -> validationError = context.getString(R.string.android_settings_pw_mismatch)
            else -> {
                validationError = null
                onSubmit(currentPassword, newPassword)
            }
        }
    }

    AlertDialog(
        onDismissRequest = { if (!inFlight) onDismiss() },
        properties = TextFieldDialogProperties,
        modifier = Modifier.textFieldDialogWidth(),
        containerColor = colors.surfaceHigh,
        titleContentColor = colors.textPrimary,
        textContentColor = colors.textSecondary,
        title = {
            Text(text = stringResource(R.string.android_settings_change_password), style = type.titleMd, color = colors.textPrimary)
        },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = stringResource(R.string.android_settings_pw_desc),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
                OutlinedTextField(
                    value = currentPassword,
                    onValueChange = {
                        currentPassword = it
                        validationError = null
                    },
                    label = { Text(stringResource(R.string.android_settings_pw_current), style = type.bodySm) },
                    singleLine = true,
                    enabled = !inFlight,
                    visualTransformation = visualTransformation,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Next,
                    ),
                    trailingIcon = {
                        IconButton(onClick = { showPasswords = !showPasswords }) {
                            Icon(
                                imageVector = if (showPasswords) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                                contentDescription = if (showPasswords) {
                                    stringResource(R.string.android_settings_pw_hide_cd)
                                } else {
                                    stringResource(R.string.android_settings_pw_show_cd)
                                },
                                tint = colors.textMuted,
                            )
                        }
                    },
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = colors.textSecondary,
                        unfocusedBorderColor = colors.borderDefault,
                    ),
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = newPassword,
                    onValueChange = {
                        newPassword = it
                        validationError = null
                    },
                    label = { Text(stringResource(R.string.android_settings_pw_new), style = type.bodySm) },
                    singleLine = true,
                    enabled = !inFlight,
                    visualTransformation = visualTransformation,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Next,
                    ),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = colors.textSecondary,
                        unfocusedBorderColor = colors.borderDefault,
                    ),
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = confirmPassword,
                    onValueChange = {
                        confirmPassword = it
                        validationError = null
                    },
                    label = { Text(stringResource(R.string.android_settings_pw_confirm), style = type.bodySm) },
                    singleLine = true,
                    enabled = !inFlight,
                    visualTransformation = visualTransformation,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Done,
                    ),
                    keyboardActions = KeyboardActions(
                        onDone = { if (!inFlight) submit() },
                    ),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = colors.textSecondary,
                        unfocusedBorderColor = colors.borderDefault,
                    ),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (!displayedError.isNullOrBlank()) {
                    Text(
                        text = displayedError,
                        style = type.bodySm,
                        color = colors.crimsonText,
                    )
                }
            }
        },
        confirmButton = {
            Button(
                onClick = submit,
                enabled = !inFlight,
                shape = SoulbeetShapes.full,
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.leafSolid,
                    contentColor = colors.leafInk,
                ),
            ) {
                if (inFlight) {
                    CircularProgressIndicator(
                        color = colors.leafInk,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                }
                Text(stringResource(R.string.android_settings_pw_update), style = type.bodySm)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, enabled = !inFlight) {
                Text(stringResource(R.string.android_common_cancel), style = type.bodySm, color = colors.textSecondary)
            }
        },
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SettingsStreamingQualityChips(
    activeQualityKey: String,
    onSelectQualityProfile: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val isFlac = activeQualityKey == OfflineSyncWorker.PROFILE_LOSSLESS_FLAC
    val isOpus = activeQualityKey == OfflineSyncWorker.PROFILE_CELLULAR_OPUS_160
    val isAutoQuality = !isFlac && !isOpus
    FlowRow(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        SegmentedOptionChip(
            label = stringResource(R.string.android_settings_quality_auto),
            selected = isAutoQuality,
            onClick = { onSelectQualityProfile(OfflineSyncWorker.PROFILE_AUTO) },
            horizontalPadding = 12.dp,
            modifier = Modifier.widthIn(min = 72.dp),
        )
        SegmentedOptionChip(
            label = stringResource(R.string.android_settings_quality_opus),
            selected = isOpus,
            onClick = { onSelectQualityProfile(OfflineSyncWorker.PROFILE_CELLULAR_OPUS_160) },
            horizontalPadding = 12.dp,
            modifier = Modifier.widthIn(min = 72.dp),
        )
        SegmentedOptionChip(
            label = stringResource(R.string.android_settings_quality_lossless),
            selected = isFlac,
            onClick = { onSelectQualityProfile(OfflineSyncWorker.PROFILE_LOSSLESS_FLAC) },
            horizontalPadding = 12.dp,
            modifier = Modifier.widthIn(min = 72.dp),
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SettingsEndlessFeelChips(
    /** Null while it is not known. */
    endlessFeel: String?,
    onSelectEndlessFeel: (String) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    FlowRow(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        SegmentedOptionChip(
            label = stringResource(R.string.android_endless_feel_tight),
            selected = endlessFeel == ENDLESS_FEEL_TIGHT,
            onClick = { onSelectEndlessFeel(ENDLESS_FEEL_TIGHT) },
            horizontalPadding = 12.dp,
            enabled = enabled,
            modifier = Modifier.widthIn(min = 72.dp),
        )
        SegmentedOptionChip(
            label = stringResource(R.string.android_endless_feel_balanced),
            selected = endlessFeel == ENDLESS_FEEL_BALANCED,
            onClick = { onSelectEndlessFeel(ENDLESS_FEEL_BALANCED) },
            horizontalPadding = 12.dp,
            enabled = enabled,
            modifier = Modifier.widthIn(min = 72.dp),
        )
        SegmentedOptionChip(
            label = stringResource(R.string.android_endless_feel_adventurous),
            selected = endlessFeel == ENDLESS_FEEL_ADVENTUROUS,
            onClick = { onSelectEndlessFeel(ENDLESS_FEEL_ADVENTUROUS) },
            horizontalPadding = 12.dp,
            enabled = enabled,
            modifier = Modifier.widthIn(min = 72.dp),
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SettingsAutoSecondaryActionChips(
    selectedAction: LibrarySecondaryAction,
    onSelectAction: (LibrarySecondaryAction) -> Unit,
    modifier: Modifier = Modifier,
) {
    FlowRow(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        SegmentedOptionChip(
            label = stringResource(R.string.android_settings_auto_one_star),
            selected = selectedAction == LibrarySecondaryAction.DISLIKE_SKIP,
            onClick = { onSelectAction(LibrarySecondaryAction.DISLIKE_SKIP) },
            horizontalPadding = 12.dp,
            modifier = Modifier.widthIn(min = 72.dp),
        )
        SegmentedOptionChip(
            label = stringResource(R.string.android_settings_auto_track_radio),
            selected = selectedAction == LibrarySecondaryAction.START_RADIO,
            onClick = { onSelectAction(LibrarySecondaryAction.START_RADIO) },
            horizontalPadding = 12.dp,
            modifier = Modifier.widthIn(min = 72.dp),
        )
    }
}

@Composable
internal fun SegmentedOptionChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    horizontalPadding: Dp = 8.dp,
    enabled: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        selected = selected,
        onClick = { if (!selected) onClick() },
        enabled = enabled,
        color = if (selected) colors.surfaceHighest else colors.surface,
        shape = SoulbeetShapes.full,
        border = BorderStroke(
            1.dp,
            if (selected) colors.textSecondary else colors.borderSubtle,
        ),
        modifier = modifier.heightIn(min = 48.dp),
    ) {
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier.padding(horizontal = horizontalPadding, vertical = 10.dp),
        ) {
            Text(
                text = label,
                style = type.bodySm,
                color = if (selected) colors.textPrimary else colors.textSecondary,
            )
        }
    }
}

internal tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}
