package org.soulbeet.app.ui.screens

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.DocumentsContract
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.app.ActivityCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.filled.AllInclusive
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.CloudSync
import androidx.compose.material.icons.filled.DirectionsCar
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Language
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Nightlight
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Storage
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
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
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MainActivity
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.theme.LocalSoulbeetColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.soulbeet.app.data.DeviceAudioStorage
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.SheetNoticeBanner
import org.soulbeet.app.ui.localizedDescription
import org.soulbeet.app.ui.localizedLabel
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
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToInt

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun SettingsSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onToggleOled: (Boolean) -> Unit,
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
    onSelectCacheQuota: (Long) -> Unit,
    onSelectDownloadFolder: (Uri?) -> Unit,
    onClearUnpinnedCache: () -> Unit,
    onToggleAutoPinDriveMix: (Boolean) -> Unit = {},
    onToggleAutoPinStarred: (Boolean) -> Unit = {},
    onToggleAutoPinWeeklyRadar: (Boolean) -> Unit = {},
    onToggleAutoPinActiveSeasonal: (Boolean) -> Unit = {},
    onToggleWifiOnlyAutoCache: (Boolean) -> Unit = {},
    onToggleAcceptShares: (Boolean) -> Unit,
    onRetryAcceptShares: () -> Unit,
    onOpenShareHistory: () -> Unit,
    onToggleShareNotifications: (Boolean) -> Unit = {},
    onOpenChangePassword: () -> Unit,
    onDismissChangePassword: () -> Unit,
    onSubmitChangePassword: (currentPassword: String, newPassword: String) -> Unit,
    onTriggerSync: () -> Unit,
    onDrainOutbox: () -> Unit,
    onRetryFailedOutbox: () -> Unit = onDrainOutbox,
    onSignOut: () -> Unit,
    notice: UiNotice? = state.notice,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val outbox = state.outboxSummary
    var showDisconnectConfirm by remember { mutableStateOf(false) }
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
        runCatching { context.startActivity(appSettingsIntent) }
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

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding(),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 32.dp),
                verticalArrangement = Arrangement.spacedBy(18.dp),
            ) {
            Text(text = stringResource(R.string.android_settings_title), style = type.titleLg, color = colors.textPrimary)

            // 1. Server & Account Info
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderSubtle),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = state.config.username.ifBlank { stringResource(R.string.android_settings_connected_account) },
                        style = type.body,
                        color = colors.textPrimary,
                    )
                    Text(
                        text = state.config.serverUrl,
                        style = type.monoSm,
                        color = colors.textMuted,
                    )
                    if (!state.config.offlineOnly) {
                        Spacer(Modifier.size(6.dp))
                        OutlinedButton(
                            onClick = onOpenChangePassword,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                            modifier = Modifier.heightIn(min = 44.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Lock,
                                contentDescription = null,
                                tint = colors.accentText,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(Modifier.width(6.dp))
                            Text(
                                text = stringResource(R.string.android_settings_change_password),
                                style = type.bodySm,
                                color = colors.textPrimary,
                            )
                        }
                    }
                }
            }

            // 2. Appearance: True-Black OLED Mode
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 52.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Filled.Nightlight, contentDescription = null, tint = colors.accentText)
                    Column {
                        Text(stringResource(R.string.android_settings_oled_title), style = type.body, color = colors.textPrimary)
                        Text(
                            stringResource(R.string.android_settings_oled_sub),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
                Switch(
                    checked = state.config.oledMode,
                    onCheckedChange = onToggleOled,
                    colors = SwitchDefaults.colors(
                        checkedThumbColor = colors.leafInk,
                        checkedTrackColor = colors.leafSolid,
                        uncheckedThumbColor = colors.textMuted,
                        uncheckedTrackColor = colors.surface,
                    ),
                )
            }

            HorizontalDivider(color = colors.borderSubtle)

            // 2a. Language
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

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(Icons.Filled.Language, contentDescription = null, tint = colors.accentText)
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = stringResource(R.string.settings_language_label),
                            style = type.body,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = stringResource(R.string.settings_language_description),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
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

            HorizontalDivider(color = colors.borderSubtle)

            // 3. Audio Quality Profile
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                val activeQualityKey = state.config.qualityProfileKey
                val isAutoQuality = activeQualityKey != OfflineSyncWorker.PROFILE_LOSSLESS_FLAC &&
                    activeQualityKey != OfflineSyncWorker.PROFILE_CELLULAR_OPUS_160
                val isFlac = activeQualityKey == OfflineSyncWorker.PROFILE_LOSSLESS_FLAC
                val isOpus = activeQualityKey == OfflineSyncWorker.PROFILE_CELLULAR_OPUS_160
                val networkStatusLabel = if (state.playback.isUnmeteredNetwork) {
                    stringResource(R.string.android_settings_wifi_lossless)
                } else {
                    stringResource(R.string.android_settings_cellular_opus)
                }

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(Icons.Filled.GraphicEq, contentDescription = null, tint = colors.leafText)
                    Column(modifier = Modifier.weight(1f)) {
                        Text(stringResource(R.string.android_settings_quality_title), style = type.body, color = colors.textPrimary)
                        Text(
                            text = when {
                                isAutoQuality -> stringResource(R.string.android_settings_quality_auto_sub, networkStatusLabel)
                                isFlac -> stringResource(R.string.android_settings_quality_flac_sub)
                                else -> stringResource(R.string.android_settings_quality_opus_sub)
                            },
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
                SettingsStreamingQualityChips(
                    activeQualityKey = activeQualityKey,
                    onSelectQualityProfile = onSelectQualityProfile,
                )
            }

            HorizontalDivider(color = colors.borderSubtle)

            // 3a. Volume Normalization (ReplayGain)
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                val activeRgMode = ReplayGainMode.fromStorageKey(state.config.replayGainMode)
                val preampDb = ReplayGainCalculator.sanitizePreampDb(state.config.replayGainPreampDb)
                val isRgOff = activeRgMode == ReplayGainMode.OFF
                val formattedPreamp = if (abs(preampDb) < 0.05f) {
                    String.format(Locale.getDefault(), "+%.1f dB", 0.0f)
                } else if (preampDb > 0f) {
                    String.format(Locale.getDefault(), "+%.1f dB", preampDb)
                } else {
                    String.format(Locale.getDefault(), "%.1f dB", preampDb)
                }

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(Icons.Filled.Tune, contentDescription = null, tint = colors.leafText)
                    Column {
                        Text(stringResource(R.string.android_settings_replaygain_title), style = type.body, color = colors.textPrimary)
                        Text(
                            text = activeRgMode.localizedDescription(),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ReplayGainMode.entries.forEach { modeOption ->
                        SegmentedOptionChip(
                            label = modeOption.localizedLabel(),
                            selected = activeRgMode == modeOption,
                            onClick = { onSelectReplayGainMode(modeOption.storageKey) },
                            horizontalPadding = 12.dp,
                            modifier = Modifier.widthIn(min = 72.dp),
                        )
                    }
                }
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = stringResource(R.string.android_settings_preamp_gain),
                            style = type.bodySm,
                            color = if (isRgOff) colors.textMuted else colors.textPrimary,
                        )
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = formattedPreamp,
                                style = type.monoSm,
                                color = if (isRgOff) colors.textMuted else colors.textSecondary,
                            )
                            if (abs(preampDb) >= 0.05f && !isRgOff) {
                                TextButton(
                                    onClick = { onChangeReplayGainPreampDb(0.0f) },
                                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                                ) {
                                    Text(stringResource(R.string.android_common_reset), style = type.bodySm, color = colors.leafText)
                                }
                            }
                        }
                    }
                    Slider(
                        value = preampDb,
                        onValueChange = { raw ->
                            val snapped = (raw * 2f).roundToInt() / 2f
                            if (abs(snapped - preampDb) >= 0.01f) {
                                onChangeReplayGainPreampDb(snapped)
                            }
                        },
                        valueRange = ReplayGainCalculator.MIN_PREAMP_DB..ReplayGainCalculator.MAX_PREAMP_DB,
                        steps = 23,
                        enabled = !isRgOff,
                        colors = SliderDefaults.colors(
                            thumbColor = colors.leafSolid,
                            activeTrackColor = colors.leafSolid,
                            inactiveTrackColor = colors.surface,
                        ),
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text("-6 dB", style = type.monoXs, color = colors.textMuted)
                        Text("0 dB", style = type.monoXs, color = colors.textMuted)
                        Text("+6 dB", style = type.monoXs, color = colors.textMuted)
                    }
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            // 3b. Endless Playback
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                val endlessEnabled = state.playback.endlessEnabled
                val endlessFeel = state.playback.endlessFeel
                val endlessBatchSize = state.playback.endlessBatchSize
                    .coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
                val endlessTriggerRemaining = state.playback.endlessTriggerRemaining
                    .coerceIn(MIN_ENDLESS_TRIGGER_REMAINING, MAX_ENDLESS_TRIGGER_REMAINING)
                val endlessIncludeDiscovery = state.playback.endlessIncludeDiscovery

                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Filled.AllInclusive, contentDescription = null, tint = colors.leafText)
                        Column {
                            Text(stringResource(R.string.android_settings_endless_title), style = type.body, color = colors.textPrimary)
                            Text(
                                stringResource(R.string.android_settings_endless_sub),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                    Spacer(Modifier.width(8.dp))
                    Switch(
                        checked = endlessEnabled,
                        onCheckedChange = onToggleEndlessEnabled,
                        colors = SwitchDefaults.colors(
                            checkedThumbColor = colors.leafInk,
                            checkedTrackColor = colors.leafSolid,
                            uncheckedThumbColor = colors.textMuted,
                            uncheckedTrackColor = colors.surface,
                        ),
                    )
                }

                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        text = stringResource(R.string.android_settings_endless_feel),
                        style = type.bodySm,
                        color = if (endlessEnabled) colors.textPrimary else colors.textMuted,
                    )
                    SettingsEndlessFeelChips(
                        endlessFeel = endlessFeel,
                        onSelectEndlessFeel = onSelectEndlessFeel,
                    )
                }

                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = stringResource(R.string.android_settings_endless_batch),
                            style = type.bodySm,
                            color = if (endlessEnabled) colors.textPrimary else colors.textMuted,
                        )
                        Text(
                            text = pluralStringResource(R.plurals.android_plural_tracks, endlessBatchSize, endlessBatchSize),
                            style = type.monoSm,
                            color = if (endlessEnabled) colors.textSecondary else colors.textMuted,
                        )
                    }
                    Slider(
                        value = endlessBatchSize.toFloat(),
                        onValueChange = { raw ->
                            val snapped = raw.roundToInt().coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
                            if (snapped != endlessBatchSize) {
                                onChangeEndlessBatchSize(snapped)
                            }
                        },
                        valueRange = MIN_ENDLESS_BATCH_SIZE.toFloat()..MAX_ENDLESS_BATCH_SIZE.toFloat(),
                        steps = (MAX_ENDLESS_BATCH_SIZE - MIN_ENDLESS_BATCH_SIZE - 1).coerceAtLeast(0),
                        enabled = endlessEnabled,
                        colors = SliderDefaults.colors(
                            thumbColor = colors.leafSolid,
                            activeTrackColor = colors.leafSolid,
                            inactiveTrackColor = colors.surface,
                        ),
                    )
                }

                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = stringResource(R.string.android_settings_endless_threshold),
                            style = type.bodySm,
                            color = if (endlessEnabled) colors.textPrimary else colors.textMuted,
                        )
                        Text(
                            text = pluralStringResource(
                                R.plurals.android_plural_remaining,
                                endlessTriggerRemaining,
                                endlessTriggerRemaining,
                            ),
                            style = type.monoSm,
                            color = if (endlessEnabled) colors.textSecondary else colors.textMuted,
                        )
                    }
                    Slider(
                        value = endlessTriggerRemaining.toFloat(),
                        onValueChange = { raw ->
                            val snapped = raw.roundToInt()
                                .coerceIn(MIN_ENDLESS_TRIGGER_REMAINING, MAX_ENDLESS_TRIGGER_REMAINING)
                            if (snapped != endlessTriggerRemaining) {
                                onChangeEndlessTriggerRemaining(snapped)
                            }
                        },
                        valueRange = MIN_ENDLESS_TRIGGER_REMAINING.toFloat()..MAX_ENDLESS_TRIGGER_REMAINING.toFloat(),
                        steps = (MAX_ENDLESS_TRIGGER_REMAINING - MIN_ENDLESS_TRIGGER_REMAINING - 1).coerceAtLeast(0),
                        enabled = endlessEnabled,
                        colors = SliderDefaults.colors(
                            thumbColor = colors.leafSolid,
                            activeTrackColor = colors.leafSolid,
                            inactiveTrackColor = colors.surface,
                        ),
                    )
                }

                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = stringResource(R.string.android_settings_endless_include_disc),
                            style = type.bodySm,
                            color = if (endlessEnabled) colors.textPrimary else colors.textMuted,
                        )
                        Text(
                            text = stringResource(R.string.android_settings_endless_include_disc_sub),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                    Spacer(Modifier.width(8.dp))
                    Switch(
                        checked = endlessIncludeDiscovery,
                        onCheckedChange = onToggleEndlessIncludeDiscovery,
                        enabled = endlessEnabled,
                        colors = SwitchDefaults.colors(
                            checkedThumbColor = colors.leafInk,
                            checkedTrackColor = colors.leafSolid,
                            uncheckedThumbColor = colors.textMuted,
                            uncheckedTrackColor = colors.surface,
                        ),
                    )
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            DownloadLocation(state.config.downloadTreeUri, permissionCheckRevision, onSelectDownloadFolder)

            HorizontalDivider(color = colors.borderSubtle)

            // 3c. Offline Cache Quota & Cleanup
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                val cacheStats = state.cacheStats
                val usedBytes = cacheStats?.totalAudioBytes?.toLong() ?: 0L
                val unpinnedBytes = cacheStats?.unpinnedAudioBytes?.toLong() ?: 0L
                val effectiveMaxBytes = state.config.cacheMaxAudioBytes
                    ?: cacheStats?.maxAudioBytes?.toLong()
                    ?: (4L * 1024L * 1024L * 1024L)
                val cachedCount = cacheStats?.cachedTrackCount ?: 0uL

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(Icons.Filled.Storage, contentDescription = null, tint = colors.leafText)
                    Column(modifier = Modifier.weight(1f)) {
                        Text(stringResource(R.string.android_settings_offline_cache), style = type.body, color = colors.textPrimary)
                        val cachedCountInt = cachedCount.toInt()
                        Text(
                            text = if (cacheStats == null) {
                                stringResource(R.string.android_settings_loading_cache)
                            } else {
                                stringResource(
                                    R.string.android_settings_cache_summary,
                                    FormattingUtils.formatCacheBudget(usedBytes, effectiveMaxBytes),
                                    pluralStringResource(R.plurals.android_plural_tracks, cachedCountInt, cachedCountInt),
                                    FormattingUtils.formatBytes(unpinnedBytes),
                                )
                            },
                            style = type.monoSm,
                            color = if (cacheStats == null) colors.textMuted else colors.textSecondary,
                        )
                    }
                }

                val quotaOptions = remember {
                    listOf(
                        1L * 1024L * 1024L * 1024L to "1 GB",
                        2L * 1024L * 1024L * 1024L to "2 GB",
                        4L * 1024L * 1024L * 1024L to "4 GB",
                        8L * 1024L * 1024L * 1024L to "8 GB",
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    quotaOptions.forEach { (bytes, label) ->
                        SegmentedOptionChip(
                            label = label,
                            selected = effectiveMaxBytes == bytes,
                            onClick = { onSelectCacheQuota(bytes) },
                            horizontalPadding = 4.dp,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }

                // Auto-Download on Wi-Fi toggles
                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 14.dp, vertical = 10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_settings_auto_download),
                            style = type.bodySm,
                            color = colors.textSecondary,
                            modifier = Modifier.padding(bottom = 4.dp),
                        )
                        AutoPinToggleRow(
                            title = stringResource(R.string.android_settings_autopin_drive),
                            subtitle = stringResource(R.string.android_settings_autopin_drive_sub),
                            checked = state.config.autoPinDriveMix,
                            onCheckedChange = onToggleAutoPinDriveMix,
                        )
                        AutoPinToggleRow(
                            title = stringResource(R.string.android_settings_autopin_starred),
                            subtitle = stringResource(R.string.android_settings_autopin_starred_sub),
                            checked = state.config.autoPinStarred,
                            onCheckedChange = onToggleAutoPinStarred,
                        )
                        AutoPinToggleRow(
                            title = stringResource(R.string.android_settings_autopin_radar),
                            subtitle = stringResource(R.string.android_settings_autopin_radar_sub),
                            checked = state.config.autoPinWeeklyRadar,
                            onCheckedChange = onToggleAutoPinWeeklyRadar,
                        )
                        AutoPinToggleRow(
                            title = stringResource(R.string.android_settings_autopin_seasonal),
                            subtitle = stringResource(R.string.android_settings_autopin_seasonal_sub),
                            checked = state.config.autoPinActiveSeasonal,
                            onCheckedChange = onToggleAutoPinActiveSeasonal,
                        )
                        HorizontalDivider(color = colors.borderSubtle, modifier = Modifier.padding(vertical = 4.dp))
                        AutoPinToggleRow(
                            title = stringResource(R.string.android_settings_autopin_wifi),
                            subtitle = stringResource(R.string.android_settings_autopin_wifi_sub),
                            checked = state.config.wifiOnlyAutoCache,
                            onCheckedChange = onToggleWifiOnlyAutoCache,
                        )
                    }
                }

                OutlinedButton(
                    onClick = onClearUnpinnedCache,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_settings_clear_unpinned),
                        style = type.bodySm,
                        color = colors.textPrimary,
                    )
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            // 4. Android Auto Secondary Library Action
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(Icons.Filled.DirectionsCar, contentDescription = null, tint = colors.gold)
                    Column {
                        Text(stringResource(R.string.android_settings_auto_controls), style = type.body, color = colors.textPrimary)
                        Text(
                            stringResource(R.string.android_settings_auto_controls_sub),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
                SettingsAutoSecondaryActionChips(
                    selectedAction = state.config.librarySecondaryAction,
                    onSelectAction = onSelectAutoSecondaryAction,
                )
            }

            HorizontalDivider(color = colors.borderSubtle)

            // 5. Household Sharing
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                val acceptSharesError = state.acceptSharesError
                val showAcceptSharesError = state.acceptShares == null &&
                    acceptSharesError != null &&
                    !state.config.offlineOnly
                val showAcceptSharesSpinner = (state.acceptSharesLoading && state.acceptShares == null) ||
                    state.acceptSharesSaving
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Filled.Share, contentDescription = null, tint = colors.leafText)
                        Column {
                            Text(stringResource(R.string.android_settings_accept_shares), style = type.body, color = colors.textPrimary)
                            Text(
                                text = when {
                                    state.config.offlineOnly -> stringResource(R.string.android_settings_accept_shares_offline)
                                    showAcceptSharesError -> acceptSharesError
                                    showAcceptSharesSpinner && state.acceptShares == null -> stringResource(R.string.android_settings_loading_pref)
                                    else -> stringResource(R.string.android_settings_accept_shares_sub)
                                },
                                style = type.bodySm,
                                color = if (showAcceptSharesError) colors.crimsonText else colors.textSecondary,
                            )
                        }
                    }
                    Spacer(Modifier.width(8.dp))
                    if (showAcceptSharesSpinner) {
                        Box(
                            modifier = Modifier.size(48.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    } else if (showAcceptSharesError) {
                        OutlinedButton(
                            onClick = onRetryAcceptShares,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
                            contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                            modifier = Modifier.heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.android_common_retry),
                                style = type.bodySm,
                                color = colors.textPrimary,
                            )
                        }
                    } else if (state.config.offlineOnly && state.acceptShares == null) {
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                        ) {
                            Text(
                                text = stringResource(R.string.android_common_offline_upper),
                                style = type.monoXs,
                                color = colors.textMuted,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                            )
                        }
                    } else {
                        val switchEnabled = !state.config.offlineOnly &&
                            !state.acceptSharesLoading &&
                            !state.acceptSharesSaving &&
                            state.acceptShares != null
                        Switch(
                            checked = state.acceptShares == true,
                            onCheckedChange = onToggleAcceptShares,
                            enabled = switchEnabled,
                            colors = SwitchDefaults.colors(
                                checkedThumbColor = colors.leafInk,
                                checkedTrackColor = colors.leafSolid,
                                uncheckedThumbColor = colors.textMuted,
                                uncheckedTrackColor = colors.surface,
                            ),
                        )
                    }
                }

                // Share Notifications toggle
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Notifications,
                            contentDescription = null,
                            tint = colors.leafText,
                        )
                        Column {
                            Text(stringResource(R.string.android_settings_share_notifs), style = type.body, color = colors.textPrimary)
                            Text(
                                text = stringResource(R.string.android_settings_share_notifs_sub),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                    Spacer(Modifier.width(8.dp))
                    Switch(
                        checked = state.shareNotificationsEnabled,
                        onCheckedChange = { enabled ->
                            onToggleShareNotifications(enabled)
                            if (enabled &&
                                Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                                !hasOsNotificationPermission &&
                                canRequestNotificationRuntimePermission
                            ) {
                                MainActivity.markNotificationPermissionPrompted(context)
                                hasPromptedNotificationPermission = true
                                notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                            }
                        },
                        colors = SwitchDefaults.colors(
                            checkedThumbColor = colors.leafInk,
                            checkedTrackColor = colors.leafSolid,
                            uncheckedThumbColor = colors.textMuted,
                            uncheckedTrackColor = colors.surface,
                        ),
                    )
                }

                if (
                    Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                    !hasOsNotificationPermission &&
                    state.shareNotificationsEnabled
                ) {
                    Surface(
                        color = colors.goldSurface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.4f)),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                text = if (canRequestNotificationRuntimePermission) {
                                    stringResource(R.string.android_settings_notif_perm_ask)
                                } else {
                                    stringResource(R.string.android_settings_notif_perm_blocked)
                                },
                                style = type.bodySm,
                                color = colors.gold,
                            )
                            OutlinedButton(
                                onClick = requestNotificationPermissionOrOpenSettings,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.6f)),
                                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp),
                            ) {
                                Text(
                                    text = if (canRequestNotificationRuntimePermission) {
                                        stringResource(R.string.android_settings_allow_notifs)
                                    } else {
                                        stringResource(R.string.android_settings_open_android_settings)
                                    },
                                    style = type.bodySm,
                                    color = colors.gold,
                                    maxLines = 1,
                                    softWrap = false,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }

                // Notification Sound & Style system channel link
                Surface(
                    onClick = {
                        ShareNotificationManager.ensureChannel(context)
                        val channelIntent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                            Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).apply {
                                putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
                                putExtra(Settings.EXTRA_CHANNEL_ID, ShareNotificationManager.CHANNEL_ID)
                            }
                        } else {
                            Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                                putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
                            }
                        }
                        runCatching { context.startActivity(channelIntent) }
                            .onFailure {
                                val fallback = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                                    putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
                                }
                                runCatching { context.startActivity(fallback) }
                            }
                    },
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.NotificationsActive,
                                contentDescription = null,
                                tint = colors.accentText,
                            )
                            Column {
                                Text(
                                    text = stringResource(R.string.android_settings_notif_sound),
                                    style = type.body,
                                    color = colors.textPrimary,
                                )
                                Text(
                                    text = stringResource(R.string.android_settings_notif_sound_sub),
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                )
                            }
                        }
                        Icon(
                            imageVector = Icons.Filled.ChevronRight,
                            contentDescription = stringResource(R.string.android_settings_notif_sound_cd),
                            tint = colors.textMuted,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }

                Surface(
                    onClick = onOpenShareHistory,
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.History,
                                contentDescription = null,
                                tint = colors.accentText,
                            )
                            Column {
                                Text(
                                    text = stringResource(R.string.android_settings_share_history),
                                    style = type.body,
                                    color = colors.textPrimary,
                                )
                                Text(
                                    text = stringResource(R.string.android_settings_share_history_sub),
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                )
                            }
                        }
                        Icon(
                            imageVector = Icons.Filled.ChevronRight,
                            contentDescription = stringResource(R.string.android_settings_share_history_cd),
                            tint = colors.textMuted,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            // 6. Sync & Offline Outbox Status
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderSubtle),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(Icons.Filled.CloudSync, contentDescription = null, tint = colors.leafText)
                        Column {
                            Text(stringResource(R.string.android_settings_sync_title), style = type.body, color = colors.textPrimary)
                            if (outbox == null) {
                                Text(
                                    text = stringResource(R.string.android_settings_loading_sync),
                                    style = type.monoSm,
                                    color = colors.textMuted,
                                )
                            } else {
                                val pending = outbox.pendingCount
                                val dead = outbox.deadLetterCount
                                Text(
                                    text = stringResource(
                                        R.string.android_settings_outbox_summary,
                                        pending.toString(),
                                        dead.toString(),
                                    ),
                                    style = type.monoSm,
                                    color = if (dead > 0uL) colors.crimsonText else colors.textSecondary,
                                )
                            }
                        }
                    }

                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(
                            onClick = onTriggerSync,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = if (state.isSyncing) {
                                    stringResource(R.string.android_common_syncing)
                                } else {
                                    stringResource(R.string.android_settings_sync_now)
                                },
                                style = type.bodySm,
                                color = colors.leafText,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        OutlinedButton(
                            onClick = onDrainOutbox,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.android_settings_sync_changes),
                                style = type.bodySm,
                                color = colors.textPrimary,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }

                    if (outbox != null && outbox.deadLetterCount > 0uL) {
                        OutlinedButton(
                            onClick = onRetryFailedOutbox,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.55f)),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(
                                    R.string.android_settings_retry_failed,
                                    outbox.deadLetterCount.toInt(),
                                ),
                                style = type.bodySm,
                                color = colors.crimsonText,
                            )
                        }
                    }
                }
            }

            // 6. Disconnect / Sign Out
            OutlinedButton(
                onClick = { showDisconnectConfirm = true },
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
                Text(stringResource(R.string.android_settings_disconnect_server), style = type.body, color = colors.crimsonText)
            }
            }

            SheetNoticeBanner(
                notice = notice,
                onDismiss = onDismissNotice,
                modifier = Modifier.align(Alignment.BottomCenter),
            )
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

@Composable
private fun DownloadLocation(treeUri: String?, revision: Int, onSelect: (Uri?) -> Unit) {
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
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { result ->
        result?.let(onSelect)
    }
    val unavailable = tree != null && !available
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Icon(
                Icons.Filled.Folder,
                contentDescription = null,
                tint = if (unavailable) colors.crimsonText else colors.leafText,
            )
            Column(modifier = Modifier.weight(1f)) {
                Text(stringResource(R.string.android_settings_download_location), style = type.body, color = colors.textPrimary)
                Text(
                    text = tree?.let { DeviceAudioStorage.folderName(it) }
                        ?: stringResource(R.string.android_settings_only_in_soulbeet),
                    style = type.bodySm,
                    color = when {
                        tree == null -> colors.textSecondary
                        unavailable -> colors.crimsonText
                        else -> colors.leafText
                    },
                )
            }
        }
        Text(
            text = when {
                tree == null -> stringResource(R.string.android_settings_folder_hint_private)
                !available -> stringResource(R.string.android_settings_folder_hint_lost)
                else -> stringResource(R.string.android_settings_folder_hint_shared)
            },
            style = type.bodySm,
            color = if (unavailable) colors.crimsonText else colors.textSecondary,
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OutlinedButton(
                onClick = {
                    picker.launch(
                        if (tree != null && available) DocumentsContract.buildDocumentUriUsingTree(
                            tree, DocumentsContract.getTreeDocumentId(tree),
                        ) else DeviceAudioStorage.musicFolder,
                    )
                },
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.borderDefault),
                contentPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp),
                modifier = Modifier.weight(1f).heightIn(min = 48.dp),
            ) {
                Text(
                    text = if (tree == null || !available) {
                        stringResource(R.string.android_settings_choose_folder)
                    } else {
                        stringResource(R.string.android_settings_change_folder)
                    },
                    style = type.bodySm,
                    color = colors.leafText,
                    textAlign = TextAlign.Center,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (tree != null) {
                TextButton(
                    onClick = { onSelect(null) },
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
                    modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_settings_use_private_storage),
                        style = type.bodySm,
                        color = colors.textPrimary,
                        textAlign = TextAlign.Center,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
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
        containerColor = colors.surfaceHigh,
        titleContentColor = colors.textPrimary,
        textContentColor = colors.textSecondary,
        title = {
            Text(text = stringResource(R.string.android_settings_change_password), style = type.titleMd, color = colors.textPrimary)
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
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
                        focusedBorderColor = colors.leafSolid,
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
                        focusedBorderColor = colors.leafSolid,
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
                        focusedBorderColor = colors.leafSolid,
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

@Composable
private fun AutoPinToggleRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = type.bodySm,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = subtitle,
                style = type.bodySm,
                color = colors.textMuted,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(Modifier.width(8.dp))
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            colors = SwitchDefaults.colors(
                checkedThumbColor = colors.leafInk,
                checkedTrackColor = colors.leafSolid,
                uncheckedThumbColor = colors.textMuted,
                uncheckedTrackColor = colors.surfaceLow,
            ),
        )
    }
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
    endlessFeel: String,
    onSelectEndlessFeel: (String) -> Unit,
    modifier: Modifier = Modifier,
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
            modifier = Modifier.widthIn(min = 72.dp),
        )
        SegmentedOptionChip(
            label = stringResource(R.string.android_endless_feel_balanced),
            selected = endlessFeel == ENDLESS_FEEL_BALANCED,
            onClick = { onSelectEndlessFeel(ENDLESS_FEEL_BALANCED) },
            horizontalPadding = 12.dp,
            modifier = Modifier.widthIn(min = 72.dp),
        )
        SegmentedOptionChip(
            label = stringResource(R.string.android_endless_feel_adventurous),
            selected = endlessFeel == ENDLESS_FEEL_ADVENTUROUS,
            onClick = { onSelectEndlessFeel(ENDLESS_FEEL_ADVENTUROUS) },
            horizontalPadding = 12.dp,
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
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        onClick = onClick,
        color = if (selected) colors.leafSurface else colors.surface,
        shape = SoulbeetShapes.full,
        border = BorderStroke(
            1.dp,
            if (selected) colors.leafText.copy(alpha = 0.5f) else colors.borderSubtle,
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
                color = if (selected) colors.leafText else colors.textSecondary,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}
