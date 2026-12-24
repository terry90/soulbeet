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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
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
    /** The method that comes back when volume is kept consistent again. */
    remembered: ReplayGainMode,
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
            VolumeLink(mode, remembered, onOpenVolume)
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
private fun VolumeLink(mode: ReplayGainMode, remembered: ReplayGainMode, onClick: () -> Unit) {
    val method = stringResource(R.string.android_settings_replaygain_title)
    val off = stringResource(R.string.settings_audio_rg_off)
    val word = stringResource(
        when (if (mode == ReplayGainMode.OFF) remembered else mode) {
            ReplayGainMode.ALBUM -> R.string.settings_audio_rg_album
            ReplayGainMode.AUTO -> R.string.settings_audio_rg_auto
            ReplayGainMode.TRACK, ReplayGainMode.OFF -> R.string.settings_audio_rg_track
        },
    )
    val chosen = if (mode == ReplayGainMode.OFF) off else word
    SettingLine(onClick, Modifier.semantics { contentDescription = "$method, $chosen" }) {
        // As wide as the longer of the two, so that the arrow stays when the switch is used.
        Box(Modifier.testTag("volume-method")) {
            LinkWords(word, Modifier.shownIf(mode != ReplayGainMode.OFF))
            LinkWords(off, Modifier.shownIf(mode == ReplayGainMode.OFF))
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
private fun SettingLine(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    words: @Composable () -> Unit,
) {
    Surface(
        onClick = onClick,
        enabled = enabled,
        color = Color.Transparent,
        modifier = modifier.fillMaxWidth().padding(end = SwitchRoom).heightIn(min = 48.dp),
    ) {
        Row(Modifier.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f, fill = false)) { words() }
            Icon(Icons.Filled.ChevronRight, null, Modifier.size(Arrow), LocalSoulbeetColors.current.textSecondary)
        }
    }
}

/** A switch and the room before it. */
private val SwitchRoom = 62.dp

private val Arrow = 16.dp
private val LinkGap = 4.dp

/** The sign of a status and the room after it. */
private val StatusSign = 24.dp

/**
 * The sentence and the link under it are one box. Words that are longer than the sentence take all of
 * it, and Retry stands where the link stood, so that no line is kept empty.
 */
@Composable
private fun ContinueSetting(
    playback: MediaPlaybackUiState,
    onToggle: (Boolean) -> Unit,
    onOpenQueue: () -> Unit,
    onRetry: () -> Unit,
) {
    val sync = playback.endlessSync
    val known = sync != FfiEndlessSync.LOADING && sync != FfiEndlessSync.UNAVAILABLE
    val sentence = stringResource(R.string.settings_endless_continuation_description)
    val loading = stringResource(R.string.android_settings_loading_pref)
    val offline = stringResource(R.string.android_settings_endless_offline)
    val failed = stringResource(R.string.android_settings_endless_failed)
    val unavailable = stringResource(R.string.android_settings_endless_unavailable)
    val conflict = stringResource(R.string.android_settings_endless_conflict)
    val notSaved = stringResource(R.string.settings_common_not_saved)
    val link = stringResource(R.string.settings_advanced_queue)
    val retries = sync == FfiEndlessSync.FAILED || sync == FfiEndlessSync.UNAVAILABLE
    val said = when (sync) {
        FfiEndlessSync.LOADING -> loading
        FfiEndlessSync.OFFLINE -> offline
        FfiEndlessSync.FAILED -> failed
        FfiEndlessSync.UNAVAILABLE -> unavailable
        FfiEndlessSync.CONFLICT -> conflict
        FfiEndlessSync.CURRENT -> null
    }
    // The link and Retry take one place in turn.
    val place = remember { PressPlace() }
    BoxWithConstraints {
        val measurer = rememberTextMeasurer()
        val density = LocalDensity.current
        val style = LocalSoulbeetTypography.current.bodySm
        val width = constraints.maxWidth
        fun high(words: String, room: Int, font: TextStyle = style) =
            measurer.measure(words, font, constraints = Constraints(maxWidth = room.coerceAtLeast(0))).size.height
        with(density) {
            // With very large text a long word is wider than the room beside the switch.
            val beside = listOf(sentence, offline, failed, unavailable, conflict).all {
                measurer.measure(it, style).multiParagraph.minIntrinsicWidth <= width - (SwitchRoom + StatusSign).roundToPx()
            }
            val column = if (beside) width - SwitchRoom.roundToPx() else width
            val signed = column - StatusSign.roundToPx()
            val usual = high(sentence, column)
            val gap = LinkGap.roundToPx()
            val linkHigh = maxOf(
                48.dp.roundToPx(),
                high(link, width - (SwitchRoom + Arrow).roundToPx(), style.copy(fontWeight = FontWeight.Medium)) +
                    (LinkGap * 2).roundToPx(),
            )
            // Nothing, unless very large text makes a state longer than the whole box.
            val spare = maxOf(
                0,
                maxOf(high(failed, signed), high(unavailable, signed)) - usual - gap,
                maxOf(high(loading, column), high(offline, column), high(conflict, column)) - usual - gap - linkHigh,
            )
            val takesBox = retries || (said != null && high(said, column) > usual + spare)
            val words = @Composable {
                InPlaceOf(
                    sentence = sentence,
                    status = when {
                        retries -> ({ SettingStatus(reason = said.orEmpty()) })
                        said != null -> ({ SettingsDetail(said) })
                        playback.endlessNotSaved -> ({ SettingStatus(problem = notSaved) })
                        else -> null
                    },
                    below = (spare + if (takesBox) gap + linkHigh else 0).toDp(),
                )
            }
            Column {
                SettingsToggle(
                    title = stringResource(R.string.android_settings_endless_title),
                    subtitle = null,
                    checked = playback.endlessEnabled.takeIf { known },
                    onCheckedChange = onToggle,
                    enabled = sync != FfiEndlessSync.CONFLICT,
                    wordsBelow = true,
                    words = words.takeIf { beside },
                )
                if (!beside) Box(Modifier.padding(top = LinkGap)) { words() }
                Box(Modifier.padding(top = LinkGap + spare.toDp())) {
                    SettingLine(
                        onClick = { if (place.press()) onOpenQueue() },
                        modifier = Modifier.shownIf(!takesBox),
                        enabled = !takesBox,
                    ) { LinkWords(link) }
                    if (retries) {
                        RetryButton({ if (place.press()) onRetry() }, Modifier.align(Alignment.CenterStart))
                    }
                }
            }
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
