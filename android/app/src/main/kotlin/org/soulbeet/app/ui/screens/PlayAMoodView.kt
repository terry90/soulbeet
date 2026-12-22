package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.AudioAnalysisTierUi
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.ContextualMixTrackUi
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.HourWindowUi
import org.soulbeet.app.data.MoodStage
import org.soulbeet.app.data.SaveVibeMixRequestUi
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibePresetUi
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.WeatherConditionUi
import org.soulbeet.app.data.defaultVibePresets
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.localizedLabel
import org.soulbeet.app.ui.localizedSubtitle
import org.soulbeet.app.ui.localizedTitle
import org.soulbeet.app.ui.localizedWeekdayShort

private data class TimeWindowPreset(
    @StringRes val labelRes: Int,
    val window: HourWindowUi?,
)

private val TIME_WINDOW_PRESETS = listOf(
    TimeWindowPreset(R.string.android_mood_time_any, null),
    TimeWindowPreset(R.string.android_mood_time_morning, HourWindowUi(6, 11)),
    TimeWindowPreset(R.string.android_mood_time_afternoon, HourWindowUi(11, 17)),
    TimeWindowPreset(R.string.android_mood_time_evening, HourWindowUi(17, 21)),
    TimeWindowPreset(R.string.android_mood_time_late_night, HourWindowUi(21, 3)),
)

private val WEEKDAY_NUMS = listOf(1, 2, 3, 4, 5, 6, 7)

private data class AccentOption(
    val token: String,
    @StringRes val labelRes: Int,
    val swatchColor: Color,
)

private val ACCENT_OPTIONS = listOf(
    AccentOption("leaf", R.string.android_mood_accent_mint, Color(0xFF00E58D)),
    AccentOption("accent", R.string.android_mood_accent_magenta, Color(0xFFF472F4)),
    AccentOption("gold", R.string.android_mood_accent_amber, Color(0xFFFFD166)),
    AccentOption("sky", R.string.android_mood_accent_sky, Color(0xFF7DD3FC)),
    AccentOption("coral", R.string.android_mood_accent_coral, Color(0xFFFB7185)),
)

@Composable
fun PlayAMoodView(
    vibeState: VibeStudioUiState,
    online: Boolean,
    artAuthority: String,
    onApplyPreset: (VibePresetUi) -> Unit,
    onPlayPreset: (VibePresetUi) -> Unit,
    onUpdateFilter: (VibeFilterUi) -> Unit,
    onResetFilter: () -> Unit,
    onPlaySample: (ContextualMixTrackUi) -> Unit,
    onSaveAsNew: () -> Unit,
    onRowAboveClosed: (height: Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val capabilities = vibeState.capabilities
    val stage = vibeState.moodStage(online)
    Column(modifier.fillMaxWidth().testTag("PlayAMood")) {
        vibeState.tuningMix?.let { mix ->
            EditingStrip(title = mix.displayTitle, onSaveAsNew = onSaveAsNew)
            Spacer(Modifier.height(16.dp))
        }
        QuickMoodsHeading(canReset = !vibeState.filter.isEmpty, onReset = onResetFilter)
        if (capabilities == null) {
            MoodSkeleton()
        } else {
            val selected = vibeState.selectedPreset
            CardGrid(capabilities.presets.ifEmpty { defaultVibePresets() }) { preset, cell ->
                MoodCard(
                    sleeve = preset.sleeve(),
                    title = preset.localizedTitle(),
                    hint = preset.localizedSubtitle(),
                    selected = preset.id == selected?.id,
                    starting = vibeState.startingMood == preset.filter,
                    onSelect = { onApplyPreset(preset) },
                    onPlay = { onPlayPreset(preset) },
                    modifier = cell,
                )
            }
            Spacer(Modifier.height(16.dp))
            ScanNotice(capabilities.tier)
            MoodFilterCard(
                capabilities = capabilities,
                filter = vibeState.filter,
                onFilterChange = onUpdateFilter,
                onRowAboveClosed = onRowAboveClosed,
            )
            Spacer(Modifier.height(16.dp))
            MoodSamples(
                stage = stage,
                songs = vibeState.moodPreview.response?.tracks.orEmpty().take(SAMPLE_ROWS),
                artAuthority = artAuthority,
                onPlay = onPlaySample,
            )
        }
    }
}

private const val SAMPLE_ROWS = 6

private val MoodCardShape = RoundedCornerShape(14.dp)

private fun VibePresetUi.sleeve(): String = when (id) {
    "late_night_calm" -> "late_night"
    "upbeat_sunny" -> "sunny_day"
    "focus_instrumental" -> "focus"
    else -> "deep_cuts"
}

@Composable
private fun EditingStrip(title: String, onSaveAsNew: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(color = colors.surfaceHigh, shape = MoodCardShape, modifier = Modifier.fillMaxWidth()) {
        Row(
            Modifier.padding(start = 14.dp, top = 4.dp, bottom = 4.dp, end = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f).padding(vertical = 4.dp)) {
                Text(
                    stringResource(R.string.vibe_mood_editing, title),
                    style = type.body.copy(fontWeight = FontWeight.SemiBold, lineHeight = 20.sp),
                    color = colors.textPrimary,
                )
                Text(stringResource(R.string.vibe_mood_editing_note), style = type.bodySm, color = colors.textSecondary)
            }
            TextButton(
                onClick = onSaveAsNew,
                contentPadding = PaddingValues(horizontal = 12.dp),
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text(
                    stringResource(R.string.vibe_mood_save_as_new),
                    style = type.body.copy(fontSize = 14.sp, fontWeight = FontWeight.SemiBold, lineHeight = 18.sp),
                    color = colors.textPrimary,
                )
            }
        }
    }
}

@Composable
private fun QuickMoodsHeading(canReset: Boolean, onReset: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            stringResource(R.string.vibe_mood_quick_moods),
            style = type.titleMd.copy(fontSize = 17.sp, lineHeight = 22.sp),
            color = colors.textPrimary,
            modifier = Modifier.weight(1f).semantics { heading() },
        )
        // Holds its room without filters too, so the title never breaks anew beside it.
        Row(
            Modifier
                .then(if (canReset) Modifier else Modifier.alpha(0f).clearAndSetSemantics {})
                .clip(SoulbeetShapes.sm)
                .clickable(enabled = canReset, role = Role.Button, onClick = onReset)
                .heightIn(min = 48.dp)
                .testTag("MoodReset"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                Icons.Filled.Refresh,
                contentDescription = null,
                tint = colors.textSecondary,
                modifier = Modifier.size(16.dp),
            )
            Text(
                stringResource(R.string.vibe_mood_reset),
                style = type.body.copy(fontSize = 14.sp, fontWeight = FontWeight.SemiBold),
                color = colors.textSecondary,
                maxLines = 1,
            )
        }
    }
}

@Composable
private fun <T> CardGrid(cards: List<T>, card: @Composable (T, Modifier) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        cards.chunked(2).forEach { pair ->
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                pair.forEach { card(it, Modifier.weight(1f)) }
                if (pair.size == 1) Spacer(Modifier.weight(1f))
            }
        }
    }
}

/** What the scan has not found out yet. */
@Composable
private fun ScanNotice(tier: AudioAnalysisTierUi) {
    val (title, detail) = when (tier) {
        AudioAnalysisTierUi.FULL_AUDIO -> return
        AudioAnalysisTierUi.BASIC_AUDIO -> R.string.vibe_mood_basic_audio_fallback to R.string.vibe_mood_basic_audio_detail
        AudioAnalysisTierUi.LIBRARY_ONLY -> R.string.vibe_mood_library_only_title to R.string.vibe_mood_library_only_fallback
    }
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = MoodCardShape,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth().padding(bottom = 16.dp),
    ) {
        Row(Modifier.padding(horizontal = 14.dp, vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Icon(
                Icons.Outlined.Info,
                contentDescription = null,
                tint = colors.textMuted,
                modifier = Modifier.padding(top = 1.dp).size(18.dp),
            )
            Column {
                Text(
                    stringResource(title),
                    style = type.body.copy(fontSize = 14.sp, fontWeight = FontWeight.SemiBold, lineHeight = 20.sp),
                    color = colors.textPrimary,
                )
                Text(stringResource(detail), style = type.bodySm, color = colors.textSecondary)
            }
        }
    }
}

/** The room of the cards and filters before the library has answered. */
@Composable
private fun MoodSkeleton() {
    val colors = LocalSoulbeetColors.current
    val block = Modifier
        .background(colors.surface, MoodCardShape)
        .border(1.dp, colors.borderSubtle, MoodCardShape)
    Column(Modifier.clearAndSetSemantics {}) {
        CardGrid(List(4) { it }) { _, cell -> Box(cell.height(104.dp).then(block)) }
        Spacer(Modifier.height(16.dp))
        val word = Modifier.size(width = 72.dp, height = 12.dp).background(colors.surfaceHigh, SoulbeetShapes.xs)
        Column(Modifier.testTag("MoodFilters").fillMaxWidth().then(block).padding(1.dp).padding(horizontal = 14.dp)) {
            repeat(2) {
                Column(Modifier.height(120.dp).padding(vertical = 14.dp)) {
                    Box(Modifier.height(32.dp).padding(top = 4.dp)) { Box(word) }
                    Box(Modifier.fillMaxWidth().height(36.dp).background(colors.surfaceHigh, SoulbeetShapes.xs))
                }
                HorizontalDivider(color = colors.borderSubtle)
            }
            repeat(4) { row ->
                if (row > 0) HorizontalDivider(color = colors.borderSubtle)
                Box(Modifier.height(56.dp), contentAlignment = Alignment.CenterStart) { Box(word) }
            }
        }
        Spacer(Modifier.height(16.dp))
        Column(
            Modifier.testTag("MoodSamples").fillMaxWidth().then(block).padding(1.dp).padding(start = 14.dp, end = 14.dp, top = 14.dp),
        ) {
            Box(Modifier.height(32.dp).padding(top = 4.dp)) { Box(word) }
            repeat(SAMPLE_ROWS) {
                HorizontalDivider(color = colors.borderSubtle)
                Row(
                    Modifier.height(55.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Box(Modifier.size(40.dp).background(colors.surfaceHigh, SoulbeetShapes.xs))
                    Box(word)
                }
            }
        }
    }
}

/** Six songs of the mix. They keep their room while they are not the songs of these filters. */
@Composable
private fun MoodSamples(
    stage: MoodStage,
    songs: List<ContextualMixTrackUi>,
    artAuthority: String,
    onPlay: (ContextualMixTrackUi) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val waiting = stage is MoodStage.Updating || stage is MoodStage.Stale
    val hidden = stage is MoodStage.NoMatch || songs.isEmpty()
    Surface(
        color = if (hidden) Color.Transparent else colors.surface,
        shape = MoodCardShape,
        border = BorderStroke(1.dp, if (hidden) Color.Transparent else colors.borderSubtle),
        modifier = Modifier.fillMaxWidth().testTag("MoodSamples"),
    ) {
        Column(
            Modifier
                .padding(1.dp)
                .padding(start = 14.dp, end = 14.dp, top = 14.dp)
                .heightIn(min = (32 + SAMPLE_ROWS * 56).dp)
                .alpha(if (waiting) 0.45f else 1f),
        ) {
            if (hidden) return@Column
            Text(
                stringResource(R.string.vibe_mood_samples),
                style = type.body.copy(fontSize = 14.sp, fontWeight = FontWeight.SemiBold, lineHeight = 20.sp),
                color = colors.textSecondary,
                modifier = Modifier.heightIn(min = 32.dp).semantics { heading() },
            )
            songs.forEach { song ->
                HorizontalDivider(color = colors.borderSubtle)
                MoodSample(song, enabled = stage.playable, artAuthority = artAuthority, onPlay = { onPlay(song) })
            }
        }
    }
}

@Composable
private fun MoodSample(
    song: ContextualMixTrackUi,
    enabled: Boolean,
    artAuthority: String,
    onPlay: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(
                enabled = enabled,
                role = Role.Button,
                onClickLabel = stringResource(R.string.vibe_mood_play_title, song.title),
                onClick = onPlay,
            )
            .heightIn(min = 55.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        TrackArtwork(
            coverArtId = song.songId,
            artAuthority = artAuthority,
            fallbackTitle = song.title,
            size = 40.dp,
            shape = SoulbeetShapes.xs,
        )
        Column(Modifier.weight(1f)) {
            Text(
                song.title,
                style = type.body.copy(fontSize = 14.sp, fontWeight = FontWeight.SemiBold, lineHeight = 18.sp),
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                listOfNotNull(song.artist, song.album?.takeIf { it.isNotBlank() }).joinToString(" · "),
                style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 16.sp),
                color = colors.textSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        song.durationSecs?.takeIf { it > 0L }?.let { seconds ->
            Text(
                FormattingUtils.formatDurationSecs(seconds),
                style = type.monoSm.copy(fontWeight = FontWeight.Normal),
                color = colors.textMuted,
                maxLines = 1,
            )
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

    var title by rememberSaveable(editingMix, defaultTitle) {
        mutableStateOf(editingMix?.displayTitle ?: defaultTitle)
    }
    var subtitle by rememberSaveable(editingMix) {
        mutableStateOf(editingMix?.customDescription.orEmpty())
    }
    var selectedAccent by rememberSaveable(editingMix) {
        mutableStateOf(editingMix?.selectionRules?.accent ?: "leaf")
    }
    var selectedHourWindow by rememberSaveable(editingMix) {
        mutableStateOf(editingMix?.hourWindow)
    }
    var selectedDays by rememberSaveable(editingMix) {
        mutableStateOf(editingMix?.daysOfWeek?.toSet() ?: emptySet())
    }
    var selectedWeather by rememberSaveable(editingMix) {
        mutableStateOf(editingMix?.weatherConditions?.toSet() ?: emptySet())
    }
    val hasInitialScheduleOrWeather = remember(editingMix) {
        editingMix != null && (
            editingMix.hourWindow != null ||
                editingMix.daysOfWeek.isNotEmpty() ||
                editingMix.weatherConditions.isNotEmpty()
            )
    }
    var scheduleExpanded by rememberSaveable(editingMix) {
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
                        isDuplicateDraft -> stringResource(R.string.android_living_duplicate)
                        editingMix != null -> stringResource(R.string.android_mood_edit_living_mix)
                        else -> stringResource(R.string.android_mood_save_living_mix)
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
                        contentDescription = stringResource(R.string.android_common_close),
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
                label = { Text(stringResource(R.string.android_mood_mix_name), style = type.bodySm) },
                placeholder = { Text(stringResource(R.string.android_mood_mix_name_placeholder), style = type.bodySm) },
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
                label = { Text(stringResource(R.string.android_mood_short_note), style = type.bodySm) },
                placeholder = { Text(stringResource(R.string.android_mood_short_note_placeholder), style = type.bodySm) },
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
                    text = stringResource(R.string.android_mood_card_accent),
                    style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    ACCENT_OPTIONS.forEach { option ->
                        StudioFilterChip(
                            label = stringResource(option.labelRes),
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
                                text = stringResource(R.string.android_mood_schedule_weather),
                                style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                                color = colors.textPrimary,
                            )
                            val localizedWeatherSummary = selectedWeather.map { it.localizedLabel() }.joinToString(", ")
                            Text(
                                text = if (selectedHourWindow == null && selectedDays.isEmpty() && selectedWeather.isEmpty()) {
                                    stringResource(R.string.android_mood_always_surfaced)
                                } else {
                                    buildList {
                                        selectedHourWindow?.let { add(it.formatLabel()) }
                                        if (selectedDays.isNotEmpty()) {
                                            add(ContextualMixDefinitionUi.formatDaysSummary(selectedDays.toList()))
                                        }
                                        if (localizedWeatherSummary.isNotEmpty()) {
                                            add(localizedWeatherSummary)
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
                            contentDescription = if (scheduleExpanded) {
                                stringResource(R.string.android_mood_collapse_schedule_cd)
                            } else {
                                stringResource(R.string.android_mood_expand_schedule_cd)
                            },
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
                                    text = stringResource(R.string.android_mood_time_of_day),
                                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                    color = colors.textSecondary,
                                )
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    TIME_WINDOW_PRESETS.forEach { preset ->
                                        StudioFilterChip(
                                            label = stringResource(preset.labelRes),
                                            selected = selectedHourWindow == preset.window,
                                            enabled = !isSaving,
                                            onClick = { selectedHourWindow = preset.window },
                                        )
                                    }
                                }
                            }

                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text(
                                    text = stringResource(R.string.android_mood_days_of_week),
                                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                    color = colors.textSecondary,
                                )
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    WEEKDAY_NUMS.forEach { dayNum ->
                                        val active = dayNum in selectedDays
                                        StudioFilterChip(
                                            label = localizedWeekdayShort(dayNum),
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
                                    text = stringResource(R.string.android_mood_weather_trigger),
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
                                            label = cond.localizedLabel(),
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
                        isDuplicateDraft -> stringResource(R.string.android_mood_create_copy)
                        editingMix != null -> stringResource(R.string.android_common_save_changes)
                        else -> stringResource(R.string.android_mood_save_living_btn)
                    },
                    style = type.body.copy(fontWeight = FontWeight.Bold),
                )
            }
        }
    }
}
