package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.soulbeet.app.DiscoveryMixEditor
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.MixDraft
import org.soulbeet.app.R
import org.soulbeet.app.data.friendlyDiscoveryProfileLabel
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.localizedDiscoveryProfileLabel
import org.soulbeet.core.FfiDiscoveryMix
import org.soulbeet.core.FfiDiscoveryMixSettings

@Composable
internal fun DiscoveryMixSettings(vm: MainViewModel, offline: Boolean) {
    DiscoveryMixSettings(vm.discoveryMixEditor, offline)
}

@Composable
internal fun DiscoveryMixSettings(editor: DiscoveryMixEditor, offline: Boolean) {
    val state by editor.state.collectAsStateWithLifecycle()
    LaunchedEffect(editor, offline) {
        if (!offline) editor.open()
    }
    val settings = state.settings
    if (settings == null) SettingsHeading(R.string.settings_advanced_mixes)
    when {
        offline -> SettingsDetail(stringResource(R.string.android_settings_mixes_offline))
        state.failed -> {
            SettingsDetail(stringResource(R.string.android_settings_mixes_failed), error = true)
            SettingsButton(R.string.android_common_refresh, editor::refresh)
        }
        state.loading || (settings == null && !state.unsupported) ->
            SettingsDetail(stringResource(R.string.android_settings_loading_pref))
        state.saving -> SettingsDetail(stringResource(R.string.android_settings_saving))
        settings == null -> SettingsDetail(stringResource(R.string.settings_history_unsupported))
        settings.playlistRepairNeeded -> SettingsDetail(stringResource(R.string.settings_discovery_playlist_failed), error = true)
    }
    if (settings == null) return

    val enabled = state.editable && !offline
    // What is asked about: [ALL_MIXES], [SEASONAL_MIXES] or the profile of one mix.
    var pending by rememberSaveable(settings, enabled) { mutableStateOf<String?>(null) }
    val toggle: (String, Boolean) -> Unit = { mixes, checked ->
        if (checked) editor.save(settings, settings.turned(mixes, true)) else pending = mixes
    }
    SettingsToggle(
        stringResource(R.string.settings_advanced_mixes),
        stringResource(R.string.settings_discovery_weekly_desc),
        settings.enabled,
        { toggle(ALL_MIXES, it) },
        enabled = enabled,
    )
    val active = settings.mixes.count { it.enabled }
    for (mix in settings.mixes) key(mix.profile) {
        val last = mix.enabled && active == 1
        val expanded = state.expanded == mix.profile
        val draft = state.drafts[mix.profile] ?: MixDraft()
        MixRow(
            mix = mix,
            expanded = expanded,
            last = last && settings.enabled,
            canToggle = enabled && settings.enabled && !last,
            onExpand = { editor.expand(if (expanded) null else mix.profile) },
            onToggle = { toggle(mix.profile, it) },
        ) {
            MixFields(
                mix, draft, enabled,
                onChange = { editor.edit(mix.profile, it) },
                onSave = { editor.save(settings, settings.replacing(it), mix.profile) },
                onCancel = { editor.edit(mix.profile, null) },
            )
        }
    }
    val seasonalTitle = stringResource(R.string.settings_discovery_seasonal_title)
    SettingsToggle(
        seasonalTitle,
        stringResource(R.string.settings_discovery_seasonal_desc),
        settings.seasonal,
        { toggle(SEASONAL_MIXES, it) },
        enabled = enabled,
    )
    SettingsToggle(
        stringResource(R.string.settings_discovery_skip_live_title),
        stringResource(R.string.settings_discovery_skip_live_desc),
        settings.skipLive,
        { editor.save(settings, settings.copy(skipLive = it)) },
        enabled = enabled,
    )
    pending?.let { settings.turned(it, false) }?.let { updated ->
        AlertDialog(
            onDismissRequest = { pending = null },
            title = { Text(stringResource(R.string.android_settings_mix_turn_off)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (settings.seasonal && !updated.seasonal) Text(seasonalTitle)
                    for (mix in settings.mixes) {
                        val wasActive = settings.enabled && mix.enabled
                        val staysActive = updated.enabled && updated.mixes.any { it.profile == mix.profile && it.enabled }
                        if (wasActive && !staysActive) Text(mix.displayName())
                    }
                    Text(stringResource(R.string.settings_discovery_remove_warning))
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    pending = null
                    editor.save(settings, updated)
                }) { Text(stringResource(R.string.android_settings_mix_turn_off)) }
            },
            dismissButton = {
                TextButton(onClick = { pending = null }) { Text(stringResource(R.string.android_common_cancel)) }
            },
        )
    }
}

private const val ALL_MIXES = "all mixes"
private const val SEASONAL_MIXES = "seasonal mixes"

private fun FfiDiscoveryMixSettings.turned(part: String, on: Boolean) = when (part) {
    ALL_MIXES -> copy(enabled = on)
    SEASONAL_MIXES -> copy(seasonal = on)
    else -> copy(mixes = mixes.map { if (it.profile == part) it.copy(enabled = on) else it })
}

private fun FfiDiscoveryMixSettings.replacing(mix: FfiDiscoveryMix) =
    copy(mixes = mixes.map { if (it.profile == mix.profile) mix else it })

@Composable
private fun FfiDiscoveryMix.displayName(): String =
    if (name == friendlyDiscoveryProfileLabel(profile)) localizedDiscoveryProfileLabel(profile) else name

@Composable
private fun MixRow(
    mix: FfiDiscoveryMix,
    expanded: Boolean,
    last: Boolean,
    canToggle: Boolean,
    onExpand: () -> Unit,
    onToggle: (Boolean) -> Unit,
    fields: @Composable () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val name = mix.displayName()
    val count = mix.trackCount.toInt()
    val days = mix.days.toInt()
    val length = pluralStringResource(R.plurals.vibe_modal_song_count, count, count)
    val review = pluralStringResource(R.plurals.settings_discovery_review_days, days, days)
    Surface(color = colors.surface, shape = SoulbeetShapes.md, border = BorderStroke(1.dp, colors.borderSubtle)) {
        Column(Modifier.fillMaxWidth().padding(end = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    Modifier.weight(1f).heightIn(min = 56.dp)
                        .clickable(role = Role.Button, onClick = onExpand)
                        .padding(start = 14.dp, top = 12.dp, bottom = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        Text(name, style = LocalSoulbeetTypography.current.body, color = colors.textPrimary)
                        SettingsDetail("$length · $review")
                        if (last) SettingsDetail(stringResource(R.string.settings_discovery_last_mix))
                    }
                    Icon(
                        if (expanded) Icons.Filled.ExpandMore else Icons.Filled.ChevronRight,
                        contentDescription = stringResource(if (expanded) R.string.android_common_close else R.string.android_common_edit),
                        tint = colors.textSecondary,
                    )
                }
                Switch(
                    checked = mix.enabled,
                    enabled = canToggle,
                    onCheckedChange = onToggle,
                    colors = settingsSwitchColors(),
                    modifier = Modifier.semantics { contentDescription = name },
                )
            }
            if (expanded) {
                Column(Modifier.padding(start = 14.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    fields()
                }
            }
        }
    }
}

@Composable
private fun MixFields(
    mix: FfiDiscoveryMix,
    draft: MixDraft,
    enabled: Boolean,
    onChange: (MixDraft) -> Unit,
    onSave: (FfiDiscoveryMix) -> Unit,
    onCancel: () -> Unit,
) {
    val name = mix.displayName()
    val updated = draft.applyTo(mix)
    MixField(
        R.string.settings_discovery_track_count_label, draft.count ?: mix.trackCount.toString(),
        R.string.android_settings_mix_count_range, !draft.validCount, enabled,
    ) { onChange(draft.copy(count = it.takeUnless { value -> value == mix.trackCount.toString() })) }
    MixField(
        R.string.settings_discovery_playlist_name_label, draft.name ?: name,
        R.string.settings_discovery_invalid_name, !draft.validName, enabled, KeyboardType.Text,
    ) { onChange(draft.copy(name = it.takeUnless { value -> value == name })) }
    MixField(
        R.string.settings_discovery_expires_after_label, draft.days ?: mix.days.toString(),
        R.string.android_settings_mix_days_range, !draft.validDays, enabled,
    ) { onChange(draft.copy(days = it.takeUnless { value -> value == mix.days.toString() })) }
    if (updated != null && updated.days < mix.days) {
        SettingsDetail(stringResource(R.string.settings_discovery_shorten), error = true)
    }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
        TextButton(onClick = onCancel) { Text(stringResource(R.string.android_common_cancel)) }
        Button(onClick = { updated?.let(onSave) }, enabled = enabled && updated != null && updated != mix) {
            Text(stringResource(R.string.android_common_save))
        }
    }
}

@Composable
private fun MixField(
    label: Int,
    value: String,
    error: Int,
    invalid: Boolean,
    enabled: Boolean,
    keyboard: KeyboardType = KeyboardType.Number,
    onChange: (String) -> Unit,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        modifier = Modifier.fillMaxWidth(),
        label = { Text(stringResource(label)) },
        isError = invalid,
        singleLine = true,
        enabled = enabled,
        keyboardOptions = KeyboardOptions(keyboardType = keyboard),
    )
    if (invalid) SettingsDetail(stringResource(error), error = true)
}
