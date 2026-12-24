package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.AudioAnalysisTierUi
import org.soulbeet.app.data.DecadeFacetUi
import org.soulbeet.app.data.StyleFacetUi
import org.soulbeet.app.data.VibeCapabilitiesUi
import org.soulbeet.app.data.VibeFeelUi
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibeRotationUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.ui.localizedEnergyWord
import org.soulbeet.app.ui.localizedLabel

private val ENERGY = 0..100
private val PACE = 60..180
private const val MOST_FEELS = 6
private const val MOST_STYLES = 12
private const val STYLES_SHOWN = 18

internal enum class MoodRow { FEEL, STYLE, ERA, ROTATION }

/** The row that is open. It stays open while the app runs. */
internal var openMoodRow by mutableStateOf<MoodRow?>(null)

@Composable
private fun energyRangeLabel(min: Int?, max: Int?): String {
    val low = min?.let { localizedEnergyWord(it) }
    val high = max?.let { localizedEnergyWord(it) }
    return when {
        low == null && high == null -> stringResource(R.string.vibe_energy_any)
        low == null -> stringResource(R.string.vibe_energy_up_to, high!!)
        high == null -> stringResource(R.string.vibe_energy_and_up, low)
        low == high -> low
        else -> stringResource(R.string.vibe_energy_range, low, high)
    }
}

@Composable
private fun paceRangeLabel(min: Int?, max: Int?): String = when {
    min == null && max == null -> stringResource(R.string.vibe_pace_any)
    min == null -> stringResource(R.string.vibe_pace_up_to, max.toString())
    max == null -> stringResource(R.string.vibe_pace_min_plus, min.toString())
    else -> stringResource(R.string.vibe_pace_range, min.toString(), max.toString())
}

/** The first styles of the library and every chosen one, also when a Living Mix brought it. */
internal fun offeredStyles(available: List<StyleFacetUi>, chosen: List<String>): List<StyleFacetUi> {
    val shown = available.take(STYLES_SHOWN)
    val missing = chosen.filter { name -> shown.none { it.label.equals(name, ignoreCase = true) } }
    return shown + missing.map { name ->
        available.firstOrNull { it.label.equals(name, ignoreCase = true) } ?: StyleFacetUi(name, 0)
    }
}

/** Energy and Pace, then Feel, Style, Era and Rotation as rows that open in place. */
@Composable
internal fun MoodFilterCard(
    capabilities: VibeCapabilitiesUi,
    filter: VibeFilterUi,
    onFilterChange: (VibeFilterUi) -> Unit,
    onRowAboveClosed: (height: Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    var openHeight by remember { mutableIntStateOf(0) }
    val toggle = { row: MoodRow ->
        val open = openMoodRow
        if (open != null && open < row) onRowAboveClosed(openHeight)
        openMoodRow = row.takeIf { it != open }
    }
    Surface(
        color = colors.surface,
        shape = RoundedCornerShape(14.dp),
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier.fillMaxWidth().testTag("MoodFilters"),
    ) {
        Column(Modifier.padding(1.dp).padding(horizontal = 14.dp)) {
            if (capabilities.tier != AudioAnalysisTierUi.LIBRARY_ONLY) {
                MoodRange(
                    title = stringResource(R.string.vibe_mood_energy),
                    value = energyRangeLabel(filter.energyMin, filter.energyMax),
                    isSet = filter.energyMin != null || filter.energyMax != null,
                    art = RangeArt.ENERGY,
                    bounds = ENERGY,
                    low = (filter.energyMin ?: ENERGY.first).coerceIn(ENERGY),
                    high = (filter.energyMax ?: ENERGY.last).coerceIn(ENERGY),
                    leastApart = 4,
                    ends = RangeEnd(
                        stringResource(R.string.vibe_mood_min_energy_aria),
                        localizedEnergyWord(filter.energyMin ?: ENERGY.first),
                    ) to RangeEnd(
                        stringResource(R.string.vibe_mood_max_energy_aria),
                        localizedEnergyWord(filter.energyMax ?: ENERGY.last),
                    ),
                    words = stringResource(R.string.vibe_energy_quiet) to stringResource(R.string.vibe_energy_electric),
                    onChange = { low, high ->
                        onFilterChange(
                            filter.copy(
                                energyMin = low.takeIf { it > ENERGY.first },
                                energyMax = high.takeIf { it < ENERGY.last },
                            ),
                        )
                    },
                    modifier = Modifier.padding(vertical = 14.dp),
                )
                HorizontalDivider(color = colors.borderSubtle)
                MoodRange(
                    title = stringResource(R.string.vibe_mood_pace),
                    value = paceRangeLabel(filter.bpmMin, filter.bpmMax),
                    isSet = filter.bpmMin != null || filter.bpmMax != null,
                    art = RangeArt.PACE,
                    bounds = PACE,
                    low = (filter.bpmMin ?: PACE.first).coerceIn(PACE),
                    high = (filter.bpmMax ?: PACE.last).coerceIn(PACE),
                    leastApart = 6,
                    ends = RangeEnd(
                        stringResource(R.string.vibe_mood_min_pace_aria),
                        stringResource(R.string.android_mood_bpm_single, (filter.bpmMin ?: PACE.first).toString()),
                    ) to RangeEnd(
                        stringResource(R.string.vibe_mood_max_pace_aria),
                        stringResource(R.string.android_mood_bpm_single, (filter.bpmMax ?: PACE.last).toString()),
                    ),
                    words = stringResource(R.string.vibe_pace_slow) to stringResource(R.string.vibe_pace_fast),
                    onChange = { low, high ->
                        onFilterChange(
                            filter.copy(
                                bpmMin = low.takeIf { it > PACE.first },
                                bpmMax = high.takeIf { it < PACE.last },
                            ),
                        )
                    },
                    modifier = Modifier.padding(vertical = 14.dp),
                )
                HorizontalDivider(color = colors.borderSubtle)
            }
            if (capabilities.tier == AudioAnalysisTierUi.FULL_AUDIO) {
                FeelRow(filter, onFilterChange, toggle) { openHeight = it }
                HorizontalDivider(color = colors.borderSubtle)
            }
            val styles = offeredStyles(capabilities.availableStyles, filter.styles)
            if (styles.isNotEmpty()) {
                StyleRow(styles, filter, onFilterChange, toggle) { openHeight = it }
                HorizontalDivider(color = colors.borderSubtle)
            }
            EraRow(capabilities.availableDecades, filter, onFilterChange, toggle) { openHeight = it }
            HorizontalDivider(color = colors.borderSubtle)
            RotationRow(filter, onFilterChange, toggle) { openHeight = it }
        }
    }
}

@Composable
private fun FeelRow(
    filter: VibeFilterUi,
    onFilterChange: (VibeFilterUi) -> Unit,
    onToggle: (MoodRow) -> Unit,
    onHeight: (Int) -> Unit,
) {
    val names = filter.feels.map { it.localizedLabel() }
    MoodRowSection(
        tag = "feel",
        title = stringResource(R.string.vibe_mood_feel),
        value = names.joinToString().ifEmpty { stringResource(R.string.vibe_mood_any_feel) },
        isSet = names.isNotEmpty(),
        chosenOf = chosenOf(names.size, MOST_FEELS),
        open = openMoodRow == MoodRow.FEEL,
        onToggle = { onToggle(MoodRow.FEEL) },
        onHeight = onHeight,
    ) {
        MoodChoices(
            (VibeFeelUi.PRIMARY + (filter.feels - VibeFeelUi.PRIMARY.toSet())).map { feel ->
                val chosen = feel in filter.feels
                MoodChoice(
                    label = feel.localizedLabel(),
                    chosen = chosen,
                    enabled = chosen || filter.feels.size < MOST_FEELS,
                ) {
                    onFilterChange(filter.copy(feels = if (chosen) filter.feels - feel else filter.feels + feel))
                }
            },
        )
    }
}

@Composable
private fun StyleRow(
    styles: List<StyleFacetUi>,
    filter: VibeFilterUi,
    onFilterChange: (VibeFilterUi) -> Unit,
    onToggle: (MoodRow) -> Unit,
    onHeight: (Int) -> Unit,
) {
    MoodRowSection(
        tag = "style",
        title = stringResource(R.string.vibe_mood_style),
        value = filter.styles.joinToString().ifEmpty { stringResource(R.string.vibe_mood_all_library_styles) },
        isSet = filter.styles.isNotEmpty(),
        chosenOf = chosenOf(filter.styles.size, MOST_STYLES),
        open = openMoodRow == MoodRow.STYLE,
        onToggle = { onToggle(MoodRow.STYLE) },
        onHeight = onHeight,
    ) {
        MoodChoices(
            styles.map { style ->
                val others = filter.styles.filterNot { it.equals(style.label, ignoreCase = true) }
                val chosen = others.size < filter.styles.size
                MoodChoice(
                    label = style.label,
                    chosen = chosen,
                    enabled = chosen || filter.styles.size < MOST_STYLES,
                    count = style.trackCount.takeIf { it > 0 },
                ) { onFilterChange(filter.copy(styles = if (chosen) others else others + style.label)) }
            },
        )
    }
}

@Composable
private fun EraRow(
    decades: List<DecadeFacetUi>,
    filter: VibeFilterUi,
    onFilterChange: (VibeFilterUi) -> Unit,
    onToggle: (MoodRow) -> Unit,
    onHeight: (Int) -> Unit,
) {
    val known = decades.map { (it.startYear to it.endYear) to it.label }
    val carried = filter.yearRange?.takeIf { range -> known.none { it.first == range } }
    val eras = listOf(null to stringResource(R.string.vibe_mood_any_era)) + known +
        listOfNotNull(carried?.let { it to "${it.first}-${it.second}" })
    MoodRowSection(
        tag = "era",
        title = stringResource(R.string.vibe_mood_era),
        value = eras.first { it.first == filter.yearRange }.second,
        isSet = filter.yearRange != null,
        open = openMoodRow == MoodRow.ERA,
        onToggle = { onToggle(MoodRow.ERA) },
        onHeight = onHeight,
    ) {
        MoodChoices(
            eras.map { (range, label) ->
                MoodChoice(label = label, chosen = filter.yearRange == range) {
                    onFilterChange(filter.copy(yearRange = range))
                }
            },
            most = 3,
            whole = true,
        )
    }
}

@Composable
private fun RotationRow(
    filter: VibeFilterUi,
    onFilterChange: (VibeFilterUi) -> Unit,
    onToggle: (MoodRow) -> Unit,
    onHeight: (Int) -> Unit,
) {
    MoodRowSection(
        tag = "rotation",
        title = stringResource(R.string.vibe_mood_rotation),
        value = filter.rotation.localizedLabel(),
        isSet = filter.rotation != VibeRotationUi.ALL_LIBRARY,
        open = openMoodRow == MoodRow.ROTATION,
        onToggle = { onToggle(MoodRow.ROTATION) },
        onHeight = onHeight,
    ) {
        MoodChoices(
            VibeRotationUi.entries.map { rotation ->
                MoodChoice(
                    label = rotation.localizedLabel(),
                    chosen = filter.rotation == rotation,
                    note = stringResource(
                        when (rotation) {
                            VibeRotationUi.ALL_LIBRARY -> R.string.vibe_mood_rotation_everything_hint
                            VibeRotationUi.FAVORITES_ONLY -> R.string.vibe_mood_rotation_favorites_hint
                            VibeRotationUi.UNHEARD -> R.string.vibe_mood_rotation_unheard_hint
                            VibeRotationUi.REDISCOVER -> R.string.vibe_mood_rotation_rediscover_hint
                        },
                    ),
                ) { onFilterChange(filter.copy(rotation = rotation)) }
            },
            most = 2,
        )
    }
}

@Composable
private fun chosenOf(count: Int, most: Int): String? =
    if (count == 0) null else stringResource(R.string.vibe_mood_chosen_of, count, most.toString())
