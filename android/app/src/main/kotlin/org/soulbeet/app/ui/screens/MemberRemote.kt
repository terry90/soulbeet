package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.PersonRemove
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.soulbeet.app.DeviceNames
import org.soulbeet.app.MemberRemoteState
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.SoulbeetSliderThumb
import org.soulbeet.app.ui.components.SoulbeetSliderTrack
import org.soulbeet.app.ui.components.devicePlatformIcon
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberPlayer
import kotlin.math.roundToInt
import kotlin.math.roundToLong

internal class MemberActions(
    val grant: (revision: String, deviceId: String, username: String) -> Unit,
    val revoke: (revision: String, grantId: String) -> Unit,
    val control: (FfiMemberPlayer, FfiMemberAction) -> Unit,
    val refresh: () -> Unit,
)

@Composable
internal fun MemberUnavailable(retry: () -> Unit, label: Int = R.string.member_unavailable) {
    val colors = LocalSoulbeetColors.current
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            stringResource(label), color = colors.gold,
            style = LocalSoulbeetTypography.current.bodySm,
            modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite },
        )
        TextButton(onClick = retry, modifier = Modifier.weight(1f, fill = false).heightIn(min = 48.dp)) {
            Text(stringResource(R.string.player_devices_try_again), color = colors.leafText)
        }
    }
}

@Composable
internal fun MemberLoading() {
    Box(Modifier.fillMaxWidth().heightIn(min = 64.dp), Alignment.Center) {
        CircularProgressIndicator(Modifier.size(24.dp), color = LocalSoulbeetColors.current.leafText, strokeWidth = 2.dp)
    }
}

@Composable
internal fun MemberAccessPanel(
    state: MemberRemoteState,
    actions: MemberActions,
    devices: List<FfiConnectDevice>,
    names: DeviceNames,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val access = state.access
    if (access == null) {
        if (state.unavailable) {
            MemberUnavailable(actions.refresh, R.string.member_access_error)
        } else {
            MemberLoading()
        }
        return
    }

    var chosen by remember { mutableStateOf(devices.singleOrNull()?.deviceId) }
    val device = devices.firstOrNull { it.deviceId == chosen }
    LaunchedEffect(device == null) { if (device == null) chosen = null }
    // A changed device or permission list invalidates any unfinished invitation.
    var username by remember(device?.deviceId, access.revision) { mutableStateOf("") }
    val focus = LocalFocusManager.current
    if (devices.isNotEmpty()) {
        val enabled = !state.busy
        Box {
            var choosing by remember { mutableStateOf(false) }
            Surface(
                onClick = { focus.clearFocus(); choosing = true },
                enabled = enabled,
                shape = SoulbeetShapes.md, color = colors.surface,
                border = BorderStroke(1.dp, colors.borderDefault),
            ) {
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (device != null) Icon(devicePlatformIcon(device.platform), null, tint = colors.leafText)
                    Text(
                        device?.let { names.of(it.deviceId, it.name) } ?: stringResource(R.string.member_device),
                        modifier = Modifier.weight(1f), color = colors.textPrimary, style = type.body,
                    )
                    Icon(Icons.Outlined.KeyboardArrowDown, null, tint = colors.textSecondary)
                }
            }
            DropdownMenu(expanded = choosing, onDismissRequest = { choosing = false }, containerColor = colors.surfaceHighest) {
                devices.forEach { option ->
                    key(option.deviceId) {
                        DropdownMenuItem(
                            leadingIcon = { Icon(devicePlatformIcon(option.platform), null, tint = colors.textSecondary) },
                            text = { Text(names.of(option.deviceId, option.name), color = colors.textPrimary, style = type.body) },
                            onClick = { chosen = option.deviceId; choosing = false },
                        )
                    }
                }
            }
        }
        if (device?.platform == FfiDevicePlatform.WEB) {
            Text(stringResource(R.string.member_web), style = type.bodySm, color = colors.gold)
        }
        val label = stringResource(R.string.member_username)
        OutlinedTextField(
            value = username, onValueChange = { username = it },
            singleLine = true, enabled = enabled && device != null,
            modifier = Modifier.fillMaxWidth().semantics { contentDescription = label },
            placeholder = { Text(label, style = type.body) },
            textStyle = type.body,
            shape = SoulbeetShapes.md,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Done),
            colors = OutlinedTextFieldDefaults.colors(
                focusedBorderColor = colors.leafText, unfocusedBorderColor = colors.borderDefault,
                focusedTextColor = colors.textPrimary, unfocusedTextColor = colors.textPrimary,
                focusedPlaceholderColor = colors.textSecondary, unfocusedPlaceholderColor = colors.textSecondary,
                cursorColor = colors.leafGlow,
            ),
        )
        Text(stringResource(R.string.member_help), style = type.bodySm, color = colors.textSecondary)
        Button(
            enabled = enabled && device != null && username.isNotBlank(),
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            colors = ButtonDefaults.buttonColors(containerColor = colors.leafSolid, contentColor = colors.leafInk),
            onClick = {
                focus.clearFocus()
                if (device != null) actions.grant(access.revision, device.deviceId, username.trim())
            },
        ) {
            Text(stringResource(R.string.member_allow), style = type.body.copy(fontWeight = FontWeight.SemiBold))
        }
    } else {
        Text(stringResource(R.string.player_devices_unreachable), color = colors.gold, style = type.body)
    }
    if (state.failure) {
        Text(
            stringResource(if (state.grantFailed) R.string.member_failed else R.string.member_access_error),
            style = type.bodySm, color = colors.crimsonText,
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        )
    }
    if (access.grants.isNotEmpty()) {
        val remove = stringResource(R.string.member_remove)
        val press = remember { PressPlace() }
        HorizontalDivider(color = colors.borderDefault)
        Text(
            stringResource(R.string.member_manage), color = colors.textSecondary,
            style = type.body.copy(fontWeight = FontWeight.SemiBold), modifier = Modifier.semantics { heading() },
        )
        access.grants.forEach { grant ->
            key(grant.grantId) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    val name = names.of(grant.deviceId, grant.deviceName)
                    Column(Modifier.weight(1f)) {
                        Text(grant.username, style = type.body, color = colors.textPrimary)
                        Text(name, style = type.bodySm, color = colors.textSecondary)
                    }
                    IconButton(
                        enabled = !state.busy, modifier = Modifier.size(48.dp),
                        onClick = { if (press.press()) actions.revoke(access.revision, grant.grantId) },
                    ) {
                        Icon(Icons.Outlined.PersonRemove, "$remove · ${grant.username} · $name", tint = colors.crimsonText)
                    }
                }
            }
        }
    }
}

/** Kept entirely separate from the phone's media session and library. */
@Composable
internal fun MemberPlayerPanel(player: FfiMemberPlayer, busy: Boolean, send: (FfiMemberPlayer, FfiMemberAction) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val playing = player.playing
    fun act(action: FfiMemberAction) {
        if (!busy) send(player, action)
    }
    Surface(
        modifier = Modifier.fillMaxWidth(), shape = SoulbeetShapes.md,
        color = colors.surface, border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Column(Modifier.padding(16.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                PlayingBars(still = !playing)
                Text("${player.deviceName} · ${player.owner}", color = colors.leafText, style = type.body)
            }
            Text(
                player.title, style = type.titleMd, color = colors.textPrimary,
                modifier = Modifier.padding(top = 12.dp).semantics { liveRegion = LiveRegionMode.Polite },
                maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
            Text(player.artist, style = type.bodySm, color = colors.textSecondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (player.durationMs > 0uL) {
                val duration = player.durationMs.toLong().coerceAtLeast(1)
                var now by remember(player.positionMs) { mutableLongStateOf(player.positionMs.toLong().coerceIn(0, duration)) }
                LaunchedEffect(playing, player.positionMs) {
                    if (playing) {
                        delay(1_000)
                        now = (now + 1_000).coerceAtMost(duration)
                    }
                }
                val draft = remember(busy) { mutableStateOf<Float?>(null) }
                fun position(fraction: Float) = (duration.toDouble() * fraction).roundToLong()
                val time = FormattingUtils.formatDurationMs(draft.value?.let(::position) ?: now)
                val total = FormattingUtils.formatDurationMs(duration)
                MemberSlider(
                    R.string.player_seek_aria, now.toFloat() / duration, draft, "$time / $total", !busy,
                    Modifier.fillMaxWidth(),
                ) { act(FfiMemberAction.Seek(position(it).toULong())) }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(time, style = type.monoSm, color = colors.textSecondary)
                    Text(total, style = type.monoSm, color = colors.textSecondary)
                }
            }
        }
    }
    Row(
        Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(onClick = { act(FfiMemberAction.Previous) }, enabled = !busy && playing, modifier = Modifier.size(48.dp)) {
            Icon(Icons.Filled.SkipPrevious, stringResource(R.string.android_player_prev_cd), Modifier.size(32.dp))
        }
        Surface(
            onClick = { act(if (playing) FfiMemberAction.Pause else FfiMemberAction.Play) },
            enabled = !busy, shape = CircleShape, modifier = Modifier.size(56.dp),
            color = colors.leafSolid, contentColor = colors.leafInk,
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    if (playing) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                    stringResource(if (playing) R.string.android_player_pause_cd else R.string.android_player_play_cd),
                    Modifier.size(32.dp),
                )
            }
        }
        IconButton(onClick = { act(FfiMemberAction.Next) }, enabled = !busy && playing, modifier = Modifier.size(48.dp)) {
            Icon(Icons.Filled.SkipNext, stringResource(R.string.android_player_next_cd), Modifier.size(32.dp))
        }
    }
    // Keep the transport in place when pausing hides volume.
    Box(Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
        player.volume?.takeIf { playing }?.let { volume ->
            Row(
                Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(Icons.AutoMirrored.Filled.VolumeUp, null, tint = colors.textSecondary)
                val draft = remember(busy) { mutableStateOf<Float?>(null) }
                val level = "${((draft.value ?: volume) * 100).roundToInt()}%"
                MemberSlider(R.string.player_volume_aria, volume, draft, level, !busy, Modifier.weight(1f)) {
                    act(FfiMemberAction.Volume(it))
                }
                Text(level, style = type.monoSm, color = colors.textSecondary)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MemberSlider(
    label: Int,
    value: Float,
    draft: MutableState<Float?>,
    description: String,
    enabled: Boolean,
    modifier: Modifier,
    onCommit: (Float) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val words = stringResource(label)
    val fraction = (draft.value ?: value).coerceIn(0f, 1f)
    Slider(
        value = fraction,
        enabled = enabled,
        onValueChange = { draft.value = it },
        onValueChangeFinished = {
            draft.value?.let(onCommit)
            draft.value = null
        },
        thumb = { SoulbeetSliderThumb(colors.leafGlow) },
        track = { SoulbeetSliderTrack(fraction, colors.leafSolid, colors.textMuted.copy(alpha = 0.65f)) },
        modifier = modifier.heightIn(min = 48.dp).semantics {
            contentDescription = words
            stateDescription = description
        },
    )
}
