package org.soulbeet.app.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.ReplayGainMode

/** Says whether the choices under it count for this device or for the account. */
@Composable
internal fun ScopeHeading(label: Int) {
    Text(
        stringResource(label),
        modifier = Modifier.semantics { heading() },
        style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold),
        color = LocalSoulbeetColors.current.textSecondary,
    )
}

/** The playback choices, those of this device first. Nothing here moves when the account changes. */
@Composable
internal fun PlaybackSettings(
    mode: ReplayGainMode,
    playback: MediaPlaybackUiState,
    volumeSwitch: @Composable () -> Unit,
    onOpenVolume: () -> Unit,
    onToggleContinue: (Boolean) -> Unit,
    onSelectVariety: (String) -> Unit,
    onOpenQueue: () -> Unit,
    onRetry: () -> Unit,
    onResolve: (Boolean) -> Unit,
) {
    val divider = @Composable { HorizontalDivider(color = LocalSoulbeetColors.current.borderSubtle) }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        ScopeHeading(R.string.settings_scope_device)
        Column {
            volumeSwitch()
            VolumeLink(mode, onOpenVolume)
        }
    }
    divider()
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        ScopeHeading(R.string.settings_scope_account)
        ContinueSetting(playback, onToggleContinue, onOpenQueue, onRetry)
    }
    divider()
    VarietySetting(playback, onSelectVariety, onResolve)
}

@Composable
private fun VolumeLink(mode: ReplayGainMode, onClick: () -> Unit) {
    val labels = listOf(
        ReplayGainMode.TRACK to R.string.settings_audio_rg_track,
        ReplayGainMode.ALBUM to R.string.settings_audio_rg_album,
        ReplayGainMode.AUTO to R.string.settings_audio_rg_auto,
        ReplayGainMode.OFF to R.string.settings_audio_rg_off,
    )
    val method = stringResource(R.string.android_settings_replaygain_title)
    val chosen = stringResource(labels.first { it.first == mode }.second)
    SettingLine(onClick, Modifier.semantics { contentDescription = "$method, $chosen" }) {
        // As wide as the longest, so that the arrow stays.
        Box {
            for ((each, label) in labels) LinkWords(stringResource(label), Modifier.shownIf(each == mode))
        }
    }
}

@Composable
private fun LinkWords(words: String, modifier: Modifier = Modifier) {
    Text(
        words,
        modifier = modifier,
        style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.Medium),
        color = LocalSoulbeetColors.current.textSecondary,
    )
}

/** A link under the words of a setting, up to its switch. */
@Composable
private fun SettingLine(onClick: () -> Unit, modifier: Modifier = Modifier, words: @Composable () -> Unit) {
    Surface(
        onClick = onClick,
        color = Color.Transparent,
        modifier = modifier.fillMaxWidth().padding(end = SwitchRoom).heightIn(min = 48.dp),
    ) {
        Row(Modifier.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f, fill = false)) { words() }
            Icon(Icons.Filled.ChevronRight, null, Modifier.size(16.dp), LocalSoulbeetColors.current.textSecondary)
        }
    }
}

/** A switch and the room before it. */
private val SwitchRoom = 62.dp

/** The sign of a status and the room after it. */
private val StatusSign = 24.dp

@Composable
private fun ContinueSetting(
    playback: MediaPlaybackUiState,
    onToggle: (Boolean) -> Unit,
    onOpenQueue: () -> Unit,
    onRetry: () -> Unit,
) {
    val sync = playback.endlessSync
    val known = sync != FfiEndlessSync.LOADING && sync != FfiEndlessSync.UNAVAILABLE
    val loading = stringResource(R.string.android_settings_loading_pref)
    val offline = stringResource(R.string.android_settings_endless_offline)
    val failed = stringResource(R.string.android_settings_endless_failed)
    val unavailable = stringResource(R.string.android_settings_endless_unavailable)
    val conflict = stringResource(R.string.android_settings_endless_conflict)
    val sentence = stringResource(R.string.settings_endless_continuation_description)
    val longer = listOf(offline, failed, conflict)
    val words = @Composable {
        InPlaceOf(
            sentence = sentence,
            status = when {
                sync == FfiEndlessSync.LOADING -> ({ SettingsDetail(loading) })
                sync == FfiEndlessSync.OFFLINE -> ({ SettingsDetail(offline) })
                sync == FfiEndlessSync.FAILED -> ({ SettingStatus(reason = failed, onRetry = onRetry) })
                sync == FfiEndlessSync.UNAVAILABLE -> ({ SettingStatus(reason = unavailable, onRetry = onRetry) })
                sync == FfiEndlessSync.CONFLICT -> ({ SettingsDetail(conflict) })
                playback.endlessNotSaved ->
                    ({ SettingStatus(problem = stringResource(R.string.settings_common_not_saved)) })
                else -> null
            },
            alsoRoomFor = longer,
        )
    }
    BoxWithConstraints {
        val measurer = rememberTextMeasurer()
        val style = LocalSoulbeetTypography.current.bodySm
        val room = with(LocalDensity.current) { constraints.maxWidth - (SwitchRoom + StatusSign).roundToPx() }
        // With very large text a long word is wider than the room beside the switch.
        val beside = (longer + sentence + unavailable).all {
            measurer.measure(it, style).multiParagraph.minIntrinsicWidth <= room
        }
        Column {
            SettingsToggle(
                title = stringResource(R.string.android_settings_endless_title),
                subtitle = null,
                checked = playback.endlessEnabled.takeIf { known },
                onCheckedChange = onToggle,
                enabled = sync != FfiEndlessSync.CONFLICT,
                words = words.takeIf { beside },
            )
            if (!beside) Box(Modifier.padding(vertical = 4.dp)) { words() }
            SettingLine(onOpenQueue) { LinkWords(stringResource(R.string.settings_advanced_queue)) }
        }
    }
}

@Composable
private fun VarietySetting(
    playback: MediaPlaybackUiState,
    onSelect: (String) -> Unit,
    onResolve: (Boolean) -> Unit,
) {
    val sync = playback.endlessSync
    val known = sync != FfiEndlessSync.LOADING && sync != FfiEndlessSync.UNAVAILABLE
    val conflict = sync == FfiEndlessSync.CONFLICT
    val choosable = known && playback.endlessEnabled
    // The answers to a conflict lie where the choices are.
    val place = remember { PressPlace() }
    Column(
        modifier = Modifier.alpha(if (choosable || conflict) 1f else 0.5f),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        SettingsHeading(R.string.android_settings_endless_feel)
        Box {
            val chips = @Composable {
                SettingsEndlessFeelChips(
                    endlessFeel = playback.endlessFeel.takeIf { known },
                    onSelectEndlessFeel = {
                        place.press()
                        onSelect(it)
                    },
                    modifier = Modifier.shownIf(!conflict),
                    enabled = choosable && !conflict,
                )
            }
            val answers = @Composable {
                ConflictAnswers(conflict) { mine -> if (place.press()) onResolve(mine) }
            }
            // What is not shown still keeps its room, under what is, so that it takes no press.
            if (conflict) {
                chips()
                answers()
            } else {
                answers()
                chips()
            }
        }
    }
}

/** Side by side, or one under the other where a word of them would be cut. */
@Composable
private fun ConflictAnswers(shown: Boolean, onResolve: (Boolean) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    val answers = listOf(
        true to stringResource(R.string.android_settings_endless_keep_local),
        false to stringResource(R.string.android_settings_endless_use_server),
    )
    val button = @Composable { mine: Boolean, words: String, modifier: Modifier ->
        OutlinedButton(
            onClick = { onResolve(mine) },
            enabled = shown,
            shape = SoulbeetShapes.full,
            contentPadding = PaddingValues(horizontal = AnswerSides, vertical = 4.dp),
            modifier = modifier.heightIn(min = 48.dp),
        ) {
            Text(words, style = style, color = colors.textPrimary, textAlign = TextAlign.Center)
        }
    }
    BoxWithConstraints(if (shown) Modifier else Modifier.alpha(0f).clearAndSetSemantics {}) {
        val measurer = rememberTextMeasurer()
        val half = with(LocalDensity.current) { constraints.maxWidth - 6.dp.roundToPx() } / 2
        val sides = with(LocalDensity.current) { (AnswerSides * 2).roundToPx() }
        val beside = answers.all { (_, words) ->
            measurer.measure(words, style).multiParagraph.minIntrinsicWidth <= half - sides
        }
        if (beside) {
            Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for ((mine, words) in answers) button(mine, words, Modifier.weight(1f).fillMaxHeight())
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                for ((mine, words) in answers) button(mine, words, Modifier.fillMaxWidth())
            }
        }
    }
}

private val AnswerSides = 12.dp
