package org.soulbeet.app.ui.screens

import android.content.ActivityNotFoundException
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.FolderOff
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.OfflineChange
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ListMessage
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.media.R as MediaR
import kotlin.math.ceil

/** The switch for Offline only, and how much room the saved music takes. */
@Composable
internal fun OfflineCard(state: AppUiState, onSetOffline: (Boolean) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val on = state.config.offlineOnly
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.lg,
        border = BorderStroke(1.dp, if (on) colors.gold.copy(alpha = 0.45f) else colors.borderSubtle),
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            OfflineSwitch(on, state.offlineChange, onSetOffline)
            StorageBar(state)
        }
    }
}

/** Shows the saved setting, or the wanted one while it is being saved. */
@Composable
internal fun OfflineSwitch(on: Boolean, change: OfflineChange?, onSet: (Boolean) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val failed = change?.step == OfflineChange.Step.FAILED
    val shown = if (change?.saving == true) change.on else on
    // Retry comes up where the switch was.
    val place = remember { PressPlace() }
    val set = { wanted: Boolean -> if (place.press() && change?.saving != true) onSet(wanted) }
    val title = stringResource(R.string.modal_offline_only)
    val hint = stringResource(R.string.modal_offline_hint_phone)
    val notSaved = stringResource(R.string.modal_offline_not_saved)
    val retry = stringResource(R.string.modal_retry)
    val retryStyle = type.bodySm.copy(fontWeight = FontWeight.SemiBold)
    val says = @Composable { modifier: Modifier ->
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(Gap),
            modifier = modifier
                .heightIn(min = 48.dp)
                .then(
                    if (failed) Modifier else Modifier.toggleable(shown, role = Role.Switch, onValueChange = set),
                ),
        ) {
            Icon(
                imageVector = Icons.Outlined.CloudOff,
                contentDescription = null,
                tint = if (on) colors.gold else colors.textMuted,
                modifier = Modifier.size(IconSize),
            )
            Column(Modifier.weight(1f)) {
                Text(title, style = type.body, color = colors.textPrimary)
                Box {
                    Text(
                        text = hint,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        modifier = Modifier.shownWhen(!failed),
                    )
                    Text(
                        text = notSaved,
                        style = type.bodySm,
                        color = colors.gold,
                        modifier = Modifier
                            .semantics { liveRegion = LiveRegionMode.Polite }
                            .shownWhen(failed),
                    )
                }
            }
        }
    }
    val switch = @Composable {
        Box(contentAlignment = Alignment.CenterEnd) {
            Switch(
                checked = shown,
                onCheckedChange = if (failed) null else set,
                colors = SwitchDefaults.colors(
                    checkedThumbColor = colors.leafInk,
                    checkedTrackColor = colors.gold,
                    uncheckedThumbColor = colors.textMuted,
                    uncheckedTrackColor = colors.surfaceHigh,
                ),
                // The words beside it carry the switch for TalkBack.
                modifier = Modifier.clearAndSetSemantics {}.alpha(if (failed) 0f else 1f),
            )
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .shownWhen(failed)
                    .then(
                        if (failed) {
                            Modifier.clip(SoulbeetShapes.full).clickable(role = Role.Button) { set(!on) }
                        } else {
                            Modifier
                        },
                    )
                    .heightIn(min = 48.dp),
            ) {
                Text(
                    text = retry,
                    style = retryStyle,
                    color = colors.gold,
                )
            }
        }
    }
    BoxWithConstraints {
        val words = maxOf(widestWord(title, type.body), widestWord(hint, type.bodySm), widestWord(notSaved, type.bodySm))
        val besideThem = maxOf(SwitchWidth, widestWord(retry.replace(' ', '\u00A0'), retryStyle))
        if (IconSize + Gap + words + Gap + besideThem <= maxWidth) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Gap)) {
                says(Modifier.weight(1f))
                switch()
            }
        } else {
            // Large type: beside the switch the words would break inside.
            Column(horizontalAlignment = Alignment.End, modifier = Modifier.fillMaxWidth()) {
                says(Modifier.fillMaxWidth())
                switch()
            }
        }
    }
}

private val IconSize = 24.dp
private val Gap = 12.dp
private val SwitchWidth = 52.dp

@Composable
private fun widestWord(text: String, style: TextStyle): Dp {
    val measured = rememberTextMeasurer().measure(text, style)
    return with(LocalDensity.current) { ceil(measured.multiParagraph.intrinsics.minIntrinsicWidth).toDp() }
}

/** Takes its room also while it is not shown. */
private fun Modifier.shownWhen(shown: Boolean) = if (shown) this else this.alpha(0f).clearAndSetSemantics {}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StorageBar(state: AppUiState) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val stats = state.cacheStats
    val used = stats?.totalAudioBytes?.toLong() ?: 0L
    val max = state.config.cacheMaxAudioBytes ?: stats?.maxAudioBytes?.toLong() ?: (4L * 1024L * 1024L * 1024L)
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        // Two lines in large type, where one would squeeze the numbers.
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            val count = (stats?.cachedTrackCount ?: 0UL).toInt()
            Text(
                text = stringResource(
                    R.string.android_library_offline_cache_header,
                    pluralStringResource(R.plurals.android_plural_tracks_upper, count, count),
                ),
                style = type.monoXs,
                color = colors.textMuted,
                modifier = Modifier.padding(end = 12.dp),
            )
            Text(FormattingUtils.formatCacheBudget(used, max), style = type.monoXs, color = colors.leafText)
        }
        Box(
            Modifier.fillMaxWidth().height(6.dp).clip(SoulbeetShapes.full).background(colors.surfaceHigh),
        ) {
            val share = FormattingUtils.cacheBudgetFraction(used, max)
            Box(
                Modifier
                    .fillMaxWidth(share.coerceAtLeast(if (used > 0L) 0.02f else 0f))
                    .height(6.dp)
                    .background(colors.leafSolid),
            )
        }
    }
}

@Composable
internal fun rememberDownloadFolderPicker(onResult: (Uri?) -> Unit): (Uri?) -> Unit {
    val context = LocalContext.current
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree(), onResult)
    fun unavailable() = Toast.makeText(context, R.string.modal_offline_folder, Toast.LENGTH_SHORT).show()
    return { start ->
        try {
            picker.launch(start)
        } catch (_: ActivityNotFoundException) {
            unavailable()
        } catch (_: SecurityException) {
            unavailable()
        }
    }
}

/** In place of what Library lists, while Offline only is on and nothing here can be played. */
@Composable
internal fun NothingSaved(
    state: AppUiState,
    onGoOnline: () -> Unit,
    onChooseFolder: (Uri) -> Unit,
) {
    val choose = rememberDownloadFolderPicker { it?.let(onChooseFolder) }
    if (state.downloadFolderLost) {
        ListMessage(
            icon = Icons.Outlined.FolderOff,
            title = stringResource(R.string.modal_offline_folder),
            line = stringResource(R.string.modal_offline_folder_line),
            action = stringResource(R.string.android_settings_choose_folder),
            onAction = { choose(null) },
        )
    } else {
        ListMessage(
            icon = Icons.Outlined.CloudOff,
            title = stringResource(R.string.modal_offline_nothing_phone),
            line = stringResource(R.string.modal_offline_nothing_line),
            action = stringResource(MediaR.string.player_go_online),
            onAction = onGoOnline,
            busy = state.offlineShown == OfflineShown.GOING_ONLINE,
        )
    }
}
