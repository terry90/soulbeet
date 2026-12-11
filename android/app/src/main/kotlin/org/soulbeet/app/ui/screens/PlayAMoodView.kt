package org.soulbeet.app.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.BookmarkAdd
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.rounded.Schedule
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
import androidx.compose.material3.RangeSlider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.data.AudioAnalysisTierUi
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.ContextualMixTrackUi
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.HourWindowUi
import org.soulbeet.app.data.SaveVibeMixRequestUi
import org.soulbeet.app.data.VibeFeelUi
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibePresetUi
import org.soulbeet.app.data.VibeRotationUi
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.WeatherConditionUi
import org.soulbeet.app.data.defaultVibePresets
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.TrackArtwork
import kotlin.math.roundToInt

private data class TimeWindowPreset(
    val label: String,
    val window: HourWindowUi?,
)

private val TIME_WINDOW_PRESETS = listOf(
    TimeWindowPreset("Any time", null),
    TimeWindowPreset("Morning (06-11)", HourWindowUi(6, 11)),
    TimeWindowPreset("Afternoon (11-17)", HourWindowUi(11, 17)),
    TimeWindowPreset("Evening (17-21)", HourWindowUi(17, 21)),
    TimeWindowPreset("Late Night (21-03)", HourWindowUi(21, 3)),
)

private val WEEKDAY_ITEMS = listOf(
    1 to "Mon",
    2 to "Tue",
    3 to "Wed",
    4 to "Thu",
    5 to "Fri",
    6 to "Sat",
    7 to "Sun",
)

private data class AccentOption(
    val token: String,
    val label: String,
    val swatchColor: Color,
)

private val ACCENT_OPTIONS = listOf(
    AccentOption("leaf", "Mint", Color(0xFF00E58D)),
    AccentOption("accent", "Magenta", Color(0xFFF472F4)),
    AccentOption("gold", "Amber", Color(0xFFFFD166)),
    AccentOption("sky", "Sky", Color(0xFF7DD3FC)),
    AccentOption("coral", "Coral", Color(0xFFFB7185)),
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PlayAMoodView(
    vibeState: VibeStudioUiState,
    isOfflineOnly: Boolean,
    artAuthority: String,
    onApplyPreset: (VibePresetUi) -> Unit,
    onQuickPlayPreset: (VibePresetUi) -> Unit,
    onUpdateFilter: (VibeFilterUi) -> Unit,
    onResetFilter: () -> Unit,
    onPlayNow: () -> Unit,
    onPlayPreviewTrack: (ContextualMixTrackUi) -> Unit,
    onOpenSaveMix: () -> Unit,
    onClearTuningMix: () -> Unit = {},
    onRetryLoad: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val caps = vibeState.capabilities
    val tier = vibeState.effectiveTier
    val filter = vibeState.filter
    val presets = caps?.presets?.takeIf { it.isNotEmpty() } ?: defaultVibePresets()
    val preview = vibeState.preview

    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        // Intro header + Reset action
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = if (tier == AudioAnalysisTierUi.LIBRARY_ONLY) {
                        "Library Mood & Era Mixer"
                    } else {
                        "Play a Mood"
                    },
                    style = type.titleMd,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "Pick a quick mood below or dial in a session from your library.",
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }
            if (!filter.isEmpty) {
                TextButton(
                    onClick = onResetFilter,
                    modifier = Modifier.heightIn(min = 44.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Refresh,
                        contentDescription = null,
                        tint = colors.textSecondary,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(Modifier.width(4.dp))
                    Text(
                        text = "Reset",
                        style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                        color = colors.textSecondary,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }

        // Active Tuning Context Banner (when tuning an existing Living Mix)
        vibeState.tuningMix?.let { tuning ->
            Surface(
                color = colors.leafSurface,
                shape = SoulbeetShapes.sm,
                border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.4f)),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(1.dp),
                    ) {
                        Text(
                            text = "Tuning \"${tuning.displayTitle}\"",
                            style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.leafText,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = "Tap Update Mix below to save changes in place.",
                            style = type.monoXs,
                            color = colors.textSecondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    IconButton(
                        onClick = onClearTuningMix,
                        modifier = Modifier.size(44.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Close,
                            contentDescription = "Stop tuning ${tuning.displayTitle}",
                            tint = colors.leafText,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
        }

        // Offline or Capability Status Note
        if (isOfflineOnly) {
            MoodStatusBanner(
                text = "Offline mode is on. Connect to your server to mix moods across your library.",
                isHighlight = false,
            )
        } else if (!caps?.statusNote.isNullOrBlank()) {
            MoodStatusBanner(
                text = caps!!.statusNote!!,
                isHighlight = tier == AudioAnalysisTierUi.BASIC_AUDIO,
            )
        }

        if (vibeState.capabilitiesError != null && caps == null) {
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderDefault),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Text(
                        text = vibeState.capabilitiesError,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        modifier = Modifier.weight(1f),
                    )
                    OutlinedButton(onClick = onRetryLoad) {
                        Text(text = "Retry", style = type.bodySm, color = colors.leafText)
                    }
                }
            }
        }

        // 1-Tap Quick Mood Presets (sane defaults right up front for casual listeners)
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.AutoAwesome,
                    contentDescription = null,
                    tint = colors.leafText,
                    modifier = Modifier.size(15.dp),
                )
                Text(
                    text = "Quick Moods",
                    style = type.body.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                presets.forEach { preset ->
                    val isSelected = vibeState.activePresetId == preset.id
                    MoodPresetCard(
                        preset = preset,
                        selected = isSelected,
                        enabled = !isOfflineOnly,
                        onSelect = { onApplyPreset(preset) },
                        onQuickPlay = { onQuickPlayPreset(preset) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }

        // Live Match Summary & Primary Actions (Play Now + Save as Living Mix)
        LiveMoodMatchCard(
            vibeState = vibeState,
            isOfflineOnly = isOfflineOnly,
            artAuthority = artAuthority,
            onPlayNow = onPlayNow,
            onOpenSaveMix = onOpenSaveMix,
            onResetFilter = onResetFilter,
            onPlayPreviewTrack = onPlayPreviewTrack,
        )

        // Fine-Tuning Controls Card
        Surface(
            color = colors.surfaceLow,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderSubtle),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(18.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "Fine-Tune Your Mix",
                        style = type.body.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                    )
                    val tierTag = when (tier) {
                        AudioAnalysisTierUi.FULL_AUDIO -> "FULL AUDIO"
                        AudioAnalysisTierUi.BASIC_AUDIO -> "BASIC SCAN"
                        AudioAnalysisTierUi.LIBRARY_ONLY -> "LIBRARY TAGS"
                    }
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Text(
                            text = tierTag,
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                        )
                    }
                }

                // Energy & Pace Range Sliders (active in FullAudio & BasicAudio)
                if (tier != AudioAnalysisTierUi.LIBRARY_ONLY) {
                    val energyLow = (filter.energyMin ?: 0).toFloat().coerceIn(0f, 100f)
                    val energyHigh = (filter.energyMax ?: 100).toFloat().coerceIn(energyLow, 100f)
                    val energyActive = filter.energyMin != null || filter.energyMax != null
                    val loWord = VibeFilterUi.energyWord(energyLow.roundToInt())
                    val hiWord = VibeFilterUi.energyWord(energyHigh.roundToInt())
                    val energySummary = when {
                        !energyActive -> "Any energy"
                        loWord == hiWord -> loWord
                        else -> "$loWord to $hiWord"
                    }

                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = "Energy",
                                style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                                color = colors.textPrimary,
                            )
                            Text(
                                text = energySummary,
                                style = type.monoSm,
                                color = if (energyActive) colors.leafText else colors.textMuted,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                        RangeSlider(
                            value = energyLow..energyHigh,
                            onValueChange = { range ->
                                val lo = range.start.roundToInt().coerceIn(0, 100)
                                val hi = range.endInclusive.roundToInt().coerceIn(lo, 100)
                                onUpdateFilter(
                                    filter.copy(
                                        energyMin = if (lo <= 0) null else lo,
                                        energyMax = if (hi >= 100) null else hi,
                                    ),
                                )
                            },
                            valueRange = 0f..100f,
                            enabled = !isOfflineOnly,
                            colors = SliderDefaults.colors(
                                thumbColor = colors.leafGlow,
                                activeTrackColor = colors.leafSolid,
                                inactiveTrackColor = colors.surfaceHighest,
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("Quiet", style = type.monoXs, color = colors.textMuted)
                            Text("Warm", style = type.monoXs, color = colors.textMuted)
                            Text("Electric", style = type.monoXs, color = colors.textMuted)
                        }
                    }

                    val bpmLow = (filter.bpmMin ?: 60).toFloat().coerceIn(60f, 180f)
                    val bpmHigh = (filter.bpmMax ?: 180).toFloat().coerceIn(bpmLow, 180f)
                    val bpmActive = filter.bpmMin != null || filter.bpmMax != null
                    val bpmSummary = if (!bpmActive) {
                        "Any pace"
                    } else {
                        "${bpmLow.roundToInt()}-${bpmHigh.roundToInt()} BPM"
                    }

                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = "Pace",
                                style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                                color = colors.textPrimary,
                            )
                            Text(
                                text = bpmSummary,
                                style = type.monoSm,
                                color = if (bpmActive) colors.leafText else colors.textMuted,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                        RangeSlider(
                            value = bpmLow..bpmHigh,
                            onValueChange = { range ->
                                val lo = range.start.roundToInt().coerceIn(60, 180)
                                val hi = range.endInclusive.roundToInt().coerceIn(lo, 180)
                                onUpdateFilter(
                                    filter.copy(
                                        bpmMin = if (lo <= 60) null else lo,
                                        bpmMax = if (hi >= 180) null else hi,
                                    ),
                                )
                            },
                            valueRange = 60f..180f,
                            enabled = !isOfflineOnly,
                            colors = SliderDefaults.colors(
                                thumbColor = colors.leafGlow,
                                activeTrackColor = colors.leafSolid,
                                inactiveTrackColor = colors.surfaceHighest,
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("60 BPM", style = type.monoXs, color = colors.textMuted)
                            Text("120 BPM", style = type.monoXs, color = colors.textMuted)
                            Text("180 BPM", style = type.monoXs, color = colors.textMuted)
                        }
                    }
                }

                // Feel Chips (FullAudio active; calm progress note in BasicAudio)
                if (tier == AudioAnalysisTierUi.FULL_AUDIO) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(
                            text = "Feel",
                            style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                        )
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            VibeFeelUi.PRIMARY.forEach { feel ->
                                val selected = feel in filter.feels
                                StudioFilterChip(
                                    label = feel.label,
                                    selected = selected,
                                    enabled = !isOfflineOnly,
                                    onClick = {
                                        val nextFeels = if (selected) {
                                            filter.feels - feel
                                        } else if (filter.feels.size < 6) {
                                            filter.feels + feel
                                        } else {
                                            filter.feels
                                        }
                                        onUpdateFilter(filter.copy(feels = nextFeels))
                                    },
                                )
                            }
                        }
                    }
                } else if (tier == AudioAnalysisTierUi.BASIC_AUDIO) {
                    Text(
                        text = "Mood feel chips unlock automatically once 40 tracks finish scanning (${caps?.fullProfileTracks ?: 0} / 40).",
                        style = type.bodySm,
                        color = colors.textMuted,
                    )
                }

                // Style / Genre Chips
                val styles = caps?.availableStyles.orEmpty()
                if (styles.isNotEmpty()) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(
                            text = "Styles",
                            style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                        )
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            styles.take(14).forEach { facet ->
                                val selected = filter.styles.any { it.equals(facet.label, ignoreCase = true) }
                                StudioFilterChip(
                                    label = facet.label,
                                    countText = facet.trackCount.toString(),
                                    selected = selected,
                                    enabled = !isOfflineOnly,
                                    onClick = {
                                        val nextStyles = if (selected) {
                                            filter.styles.filterNot { it.equals(facet.label, ignoreCase = true) }
                                        } else if (filter.styles.size < 12) {
                                            filter.styles + facet.label
                                        } else {
                                            filter.styles
                                        }
                                        onUpdateFilter(filter.copy(styles = nextStyles))
                                    },
                                )
                            }
                        }
                    }
                }

                // Era / Decade Selector
                val decades = caps?.availableDecades.orEmpty()
                if (decades.isNotEmpty()) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(
                            text = "Era",
                            style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                        )
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            StudioFilterChip(
                                label = "Any Era",
                                selected = filter.yearRange == null,
                                enabled = !isOfflineOnly,
                                onClick = { onUpdateFilter(filter.copy(yearRange = null)) },
                            )
                            decades.forEach { dec ->
                                val range = dec.startYear to dec.endYear
                                val selected = filter.yearRange == range
                                StudioFilterChip(
                                    label = dec.label,
                                    countText = dec.trackCount.toString(),
                                    selected = selected,
                                    enabled = !isOfflineOnly,
                                    onClick = {
                                        onUpdateFilter(
                                            filter.copy(yearRange = if (selected) null else range),
                                        )
                                    },
                                )
                            }
                        }
                    }
                }

                // Rotation Filter Chips
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = "Rotation",
                        style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        VibeRotationUi.entries.forEach { rot ->
                            StudioFilterChip(
                                label = rot.label,
                                selected = filter.rotation == rot,
                                enabled = !isOfflineOnly,
                                onClick = { onUpdateFilter(filter.copy(rotation = rot)) },
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MoodStatusBanner(
    text: String,
    isHighlight: Boolean,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = if (isHighlight) colors.goldSurface else colors.surface,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(
            1.dp,
            if (isHighlight) colors.gold.copy(alpha = 0.35f) else colors.borderSubtle,
        ),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text(
            text = text,
            style = type.bodySm,
            color = if (isHighlight) colors.gold else colors.textSecondary,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
        )
    }
}

@Composable
private fun MoodPresetCard(
    preset: VibePresetUi,
    selected: Boolean,
    enabled: Boolean,
    onSelect: () -> Unit,
    onQuickPlay: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        onClick = onSelect,
        enabled = enabled,
        color = if (selected) colors.leafSurface else colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(
            1.dp,
            if (selected) colors.leafText.copy(alpha = 0.45f) else colors.borderDefault,
        ),
        modifier = modifier,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = preset.title,
                    style = type.body.copy(fontWeight = FontWeight.SemiBold),
                    color = if (selected) colors.leafText else colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = preset.subtitle,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Surface(
                onClick = onQuickPlay,
                enabled = enabled,
                color = if (selected) colors.leafSolid else colors.surfaceHigh,
                shape = CircleShape,
                modifier = Modifier.size(44.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.Filled.PlayArrow,
                        contentDescription = "Play ${preset.title}",
                        tint = if (selected) colors.leafInk else colors.leafText,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LiveMoodMatchCard(
    vibeState: VibeStudioUiState,
    isOfflineOnly: Boolean,
    artAuthority: String,
    onPlayNow: () -> Unit,
    onOpenSaveMix: () -> Unit,
    onResetFilter: () -> Unit,
    onPlayPreviewTrack: (ContextualMixTrackUi) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val preview = vibeState.preview
    val matchingCount = preview?.matchingCount ?: 0
    val canPlay = !isOfflineOnly && matchingCount > 0 && !vibeState.playNowLoading

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    val countHeadline = when {
                        vibeState.previewLoading && preview == null -> "Finding matching songs..."
                        preview != null -> "$matchingCount ${if (matchingCount == 1) "song" else "songs"} match"
                        else -> "Pick a mood to preview"
                    }
                    Text(
                        text = countHeadline,
                        style = type.titleMd,
                        color = if (matchingCount > 0) colors.leafText else colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val subtitle = preview?.generatedTitle?.takeIf { it.isNotBlank() }
                        ?: vibeState.filter.suggestedTitle()
                    Text(
                        text = subtitle,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (vibeState.previewLoading || vibeState.playNowLoading) {
                    CircularProgressIndicator(
                        color = colors.leafSolid,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }

            val summaryTags = preview?.summaryTags?.takeIf { it.isNotEmpty() }
                ?: vibeState.filter.summaryTags()
            if (summaryTags.isNotEmpty()) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    summaryTags.take(6).forEach { tag ->
                        Surface(
                            color = colors.surfaceHigh,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                        ) {
                            Text(
                                text = tag,
                                style = type.monoXs,
                                color = colors.textSecondary,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp),
                            )
                        }
                    }
                }
            }

            if (vibeState.previewError != null) {
                Text(
                    text = vibeState.previewError,
                    style = type.bodySm,
                    color = colors.crimsonText,
                )
            }

            // Primary action buttons
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Button(
                    onClick = onPlayNow,
                    enabled = canPlay,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.leafSolid,
                        contentColor = colors.leafInk,
                        disabledContainerColor = colors.surfaceHigh,
                        disabledContentColor = colors.textMuted,
                    ),
                    shape = SoulbeetShapes.full,
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 46.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.PlayArrow,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        text = "Play Now",
                        style = type.body.copy(fontWeight = FontWeight.Bold),
                        maxLines = 1,
                        softWrap = false,
                    )
                }

                OutlinedButton(
                    onClick = onOpenSaveMix,
                    enabled = !isOfflineOnly && matchingCount > 0,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier.heightIn(min = 46.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.BookmarkAdd,
                        contentDescription = null,
                        tint = if (!isOfflineOnly && matchingCount > 0) colors.textPrimary else colors.textMuted,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        text = if (vibeState.tuningMix != null) "Update Mix" else "Save Mix",
                        style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                        color = if (!isOfflineOnly && matchingCount > 0) colors.textPrimary else colors.textMuted,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }

            // Zero-match calm recovery
            if (preview != null && matchingCount == 0 && !vibeState.filter.isEmpty) {
                Surface(
                    onClick = onResetFilter,
                    color = colors.accentSurface,
                    shape = SoulbeetShapes.sm,
                    border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "No songs match this exact combination.",
                            style = type.bodySm,
                            color = colors.textPrimary,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = "Relax filters",
                            style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.accentText,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }

            // Preview tracks list (up to 6 tracks)
            val previewTracks = preview?.tracks.orEmpty()
            if (previewTracks.isNotEmpty()) {
                HorizontalDivider(color = colors.borderSubtle)
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "PREVIEW",
                        style = type.monoXs,
                        color = colors.textMuted,
                        modifier = Modifier.padding(bottom = 4.dp),
                    )
                    previewTracks.take(6).forEach { track ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(SoulbeetShapes.xs)
                                .clickable { onPlayPreviewTrack(track) }
                                .padding(vertical = 6.dp, horizontal = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            TrackArtwork(
                                coverArtId = track.songId,
                                artAuthority = artAuthority,
                                fallbackTitle = track.title,
                                size = 38.dp,
                                shape = SoulbeetShapes.xs,
                            )
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(1.dp),
                            ) {
                                Text(
                                    text = track.title,
                                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                    color = colors.textPrimary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = track.artist,
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            track.durationSecs?.takeIf { it > 0L }?.let { secs ->
                                Text(
                                    text = FormattingUtils.formatDurationSecs(secs),
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun StudioFilterChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    countText: String? = null,
    leadingDotColor: Color? = null,
    enabled: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        onClick = onClick,
        enabled = enabled,
        color = if (selected) colors.leafSurface else colors.surface,
        shape = SoulbeetShapes.full,
        border = BorderStroke(
            1.dp,
            if (selected) colors.leafText.copy(alpha = 0.45f) else colors.borderDefault,
        ),
        modifier = modifier.heightIn(min = 38.dp),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (leadingDotColor != null) {
                Box(
                    modifier = Modifier
                        .size(10.dp)
                        .clip(CircleShape)
                        .background(leadingDotColor),
                )
            } else if (selected) {
                Icon(
                    imageVector = Icons.Filled.Check,
                    contentDescription = null,
                    tint = colors.leafText,
                    modifier = Modifier.size(14.dp),
                )
            }
            Text(
                text = label,
                style = type.bodySm.copy(fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium),
                color = if (selected) colors.leafText else colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (!countText.isNullOrBlank()) {
                Text(
                    text = countText,
                    style = type.monoXs,
                    color = if (selected) colors.leafText.copy(alpha = 0.8f) else colors.textMuted,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}

/**
 * Bottom sheet for saving a Play a Mood mix or editing an existing personal Living Mix.
 * Optional Schedule & Weather fields start collapsed so casual listeners can save in 1 tap.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun SaveLivingMixSheet(
    editingMix: ContextualMixDefinitionUi?,
    defaultTitle: String,
    activeFilter: VibeFilterUi,
    isSaving: Boolean,
    errorMessage: String?,
    onDismiss: () -> Unit,
    onSaveNew: (SaveVibeMixRequestUi) -> Unit,
    onUpdateExisting: (
        existing: ContextualMixDefinitionUi,
        title: String,
        subtitle: String?,
        hourWindow: HourWindowUi?,
        daysOfWeek: List<Int>,
        weatherConditions: List<WeatherConditionUi>,
        accent: String?,
    ) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    val isDuplicateDraft = editingMix != null && editingMix.slug.isBlank()

    var title by remember(editingMix, defaultTitle) {
        mutableStateOf(editingMix?.displayTitle ?: defaultTitle)
    }
    var subtitle by remember(editingMix) {
        mutableStateOf(editingMix?.customDescription.orEmpty())
    }
    var selectedAccent by remember(editingMix) {
        mutableStateOf(editingMix?.selectionRules?.accent ?: "leaf")
    }
    var selectedHourWindow by remember(editingMix) {
        mutableStateOf(editingMix?.hourWindow)
    }
    var selectedDays by remember(editingMix) {
        mutableStateOf(editingMix?.daysOfWeek?.toSet() ?: emptySet())
    }
    var selectedWeather by remember(editingMix) {
        mutableStateOf(editingMix?.weatherConditions?.toSet() ?: emptySet())
    }
    val hasInitialScheduleOrWeather = remember(editingMix) {
        editingMix != null && (
            editingMix.hourWindow != null ||
                editingMix.daysOfWeek.isNotEmpty() ||
                editingMix.weatherConditions.isNotEmpty()
            )
    }
    var scheduleExpanded by remember(editingMix) {
        mutableStateOf(hasInitialScheduleOrWeather)
    }

    ModalBottomSheet(
        onDismissRequest = { if (!isSaving) onDismiss() },
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = when {
                        isDuplicateDraft -> "Duplicate & Customize"
                        editingMix != null -> "Edit Living Mix"
                        else -> "Save as Living Mix"
                    },
                    style = type.titleMd,
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f),
                )
                IconButton(
                    onClick = onDismiss,
                    enabled = !isSaving,
                    modifier = Modifier.size(44.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Close,
                        contentDescription = "Close",
                        tint = colors.textSecondary,
                    )
                }
            }

            val summaryTags = (editingMix?.selectionRules?.vibe ?: activeFilter).summaryTags()
            if (summaryTags.isNotEmpty()) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    summaryTags.take(6).forEach { tag ->
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                        ) {
                            Text(
                                text = tag,
                                style = type.monoXs,
                                color = colors.textSecondary,
                                modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp),
                            )
                        }
                    }
                }
            }

            OutlinedTextField(
                value = title,
                onValueChange = { if (it.length <= 80) title = it },
                label = { Text("Mix Name", style = type.bodySm) },
                placeholder = { Text("e.g. Late Night Vinyl", style = type.bodySm) },
                singleLine = true,
                enabled = !isSaving,
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = colors.leafSolid,
                    unfocusedBorderColor = colors.borderDefault,
                    focusedLabelColor = colors.leafText,
                    unfocusedLabelColor = colors.textMuted,
                    cursorColor = colors.leafSolid,
                    focusedTextColor = colors.textPrimary,
                    unfocusedTextColor = colors.textPrimary,
                ),
                modifier = Modifier.fillMaxWidth(),
            )

            OutlinedTextField(
                value = subtitle,
                onValueChange = { if (it.length <= 160) subtitle = it },
                label = { Text("Short Note (optional)", style = type.bodySm) },
                placeholder = { Text("A calm description for your mix card", style = type.bodySm) },
                maxLines = 2,
                enabled = !isSaving,
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = colors.leafSolid,
                    unfocusedBorderColor = colors.borderDefault,
                    focusedLabelColor = colors.leafText,
                    unfocusedLabelColor = colors.textMuted,
                    cursorColor = colors.leafSolid,
                    focusedTextColor = colors.textPrimary,
                    unfocusedTextColor = colors.textPrimary,
                ),
                modifier = Modifier.fillMaxWidth(),
            )

            // Sleeve Color Accent
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "Card Accent",
                    style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    ACCENT_OPTIONS.forEach { option ->
                        StudioFilterChip(
                            label = option.label,
                            leadingDotColor = option.swatchColor,
                            selected = selectedAccent == option.token,
                            enabled = !isSaving,
                            onClick = { selectedAccent = option.token },
                        )
                    }
                }
            }

            // Collapsible Schedule & Weather (collapsed by default for clean casual UX!)
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderSubtle),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.fillMaxWidth()) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable { scheduleExpanded = !scheduleExpanded }
                            .padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Schedule,
                            contentDescription = null,
                            tint = colors.accentText,
                            modifier = Modifier.size(18.dp),
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                text = "Schedule & Weather (optional)",
                                style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                                color = colors.textPrimary,
                            )
                            Text(
                                text = if (selectedHourWindow == null && selectedDays.isEmpty() && selectedWeather.isEmpty()) {
                                    "Always surfaced in Discover"
                                } else {
                                    buildList {
                                        selectedHourWindow?.let { add(it.formatLabel()) }
                                        if (selectedDays.isNotEmpty()) {
                                            add(ContextualMixDefinitionUi.formatDaysSummary(selectedDays.toList()))
                                        }
                                        if (selectedWeather.isNotEmpty()) {
                                            add(selectedWeather.joinToString(", ") { it.label })
                                        }
                                    }.joinToString(" · ")
                                },
                                style = type.monoXs,
                                color = colors.textMuted,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Icon(
                            imageVector = if (scheduleExpanded) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore,
                            contentDescription = if (scheduleExpanded) "Collapse schedule" else "Expand schedule",
                            tint = colors.textSecondary,
                        )
                    }

                    AnimatedVisibility(visible = scheduleExpanded) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(start = 14.dp, end = 14.dp, bottom = 14.dp),
                            verticalArrangement = Arrangement.spacedBy(14.dp),
                        ) {
                            HorizontalDivider(color = colors.borderSubtle)
                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text(
                                    text = "Time of Day",
                                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                    color = colors.textSecondary,
                                )
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    TIME_WINDOW_PRESETS.forEach { preset ->
                                        StudioFilterChip(
                                            label = preset.label,
                                            selected = selectedHourWindow == preset.window,
                                            enabled = !isSaving,
                                            onClick = { selectedHourWindow = preset.window },
                                        )
                                    }
                                }
                            }

                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text(
                                    text = "Days of Week",
                                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                    color = colors.textSecondary,
                                )
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    WEEKDAY_ITEMS.forEach { (dayNum, label) ->
                                        val active = dayNum in selectedDays
                                        StudioFilterChip(
                                            label = label,
                                            selected = active,
                                            enabled = !isSaving,
                                            onClick = {
                                                selectedDays = if (active) {
                                                    selectedDays - dayNum
                                                } else {
                                                    selectedDays + dayNum
                                                }
                                            },
                                        )
                                    }
                                }
                            }

                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text(
                                    text = "Weather Trigger",
                                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                    color = colors.textSecondary,
                                )
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    WeatherConditionUi.entries.forEach { cond ->
                                        val active = cond in selectedWeather
                                        StudioFilterChip(
                                            label = cond.label,
                                            selected = active,
                                            enabled = !isSaving,
                                            onClick = {
                                                selectedWeather = if (active) {
                                                    selectedWeather - cond
                                                } else {
                                                    selectedWeather + cond
                                                }
                                            },
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if (!errorMessage.isNullOrBlank()) {
                Text(
                    text = errorMessage,
                    style = type.bodySm,
                    color = colors.crimsonText,
                )
            }

            Button(
                onClick = {
                    val cleanTitle = title.trim()
                    if (cleanTitle.isEmpty()) return@Button
                    val cleanSub = subtitle.trim().takeIf { it.isNotEmpty() }
                    val sortedDays = selectedDays.sorted()
                    val weatherList = selectedWeather.toList()
                    if (editingMix != null) {
                        onUpdateExisting(
                            editingMix,
                            cleanTitle,
                            cleanSub,
                            selectedHourWindow,
                            sortedDays,
                            weatherList,
                            selectedAccent,
                        )
                    } else {
                        onSaveNew(
                            SaveVibeMixRequestUi(
                                title = cleanTitle,
                                subtitle = cleanSub,
                                filter = activeFilter,
                                hourWindow = selectedHourWindow,
                                daysOfWeek = sortedDays,
                                weatherConditions = weatherList,
                                accent = selectedAccent,
                            ),
                        )
                    }
                },
                enabled = !isSaving && title.trim().isNotEmpty(),
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.leafSolid,
                    contentColor = colors.leafInk,
                    disabledContainerColor = colors.surfaceHigh,
                    disabledContentColor = colors.textMuted,
                ),
                shape = SoulbeetShapes.full,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp),
            ) {
                if (isSaving) {
                    CircularProgressIndicator(
                        color = colors.leafInk,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                }
                Text(
                    text = when {
                        isDuplicateDraft -> "Create Copy"
                        editingMix != null -> "Save Changes"
                        else -> "Save Living Mix"
                    },
                    style = type.body.copy(fontWeight = FontWeight.Bold),
                )
            }
        }
    }
}
