package org.soulbeet.app.ui.components

import android.database.ContentObserver
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import org.soulbeet.app.ui.localizedCompactPreparationPillLabel
import org.soulbeet.app.ui.localizedMixSleeveMeta
import org.soulbeet.app.ui.localizedMixSleeveTag
import org.soulbeet.app.ui.localizedMixTitle
import org.soulbeet.app.ui.localizedPreparationStatusLabel
import androidx.lifecycle.repeatOnLifecycle
import java.util.Locale
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.theme.SpaceGroteskFamily

enum class MixSleeveLayout {
    WIDE,
    SQUARE,
}

enum class MixMotif {
    // Weather (4)
    RAINY_DAY,
    SNOW_DAY,
    STORM_NIGHT,
    SUNNY_DAY,

    // Moments & Weekdays (8)
    DRIVE,
    EVENING_UNWIND,
    FRIDAY_NIGHT,
    MORNING,
    FOCUS,
    DINNER_GROOVE,
    LATE_NIGHT,
    SUNDAY_MORNING,

    // Collection & Decades (5)
    FORGOTTEN_GEMS,
    FRESH_ARRIVALS,
    DECADE_80S,
    DECADE_90S,
    DECADE_2000S,

    // Rolling (3)
    ROLLING_COMFORT,
    ROLLING_RADAR,
    ROLLING_DEEP_CUTS,

    // Seasonals (13)
    SEASONAL_WINTER_HOLIDAY,
    SEASONAL_NEW_YEARS_EVE,
    SEASONAL_COZY_WINTER,
    SEASONAL_LUNAR_NEW_YEAR,
    SEASONAL_VALENTINES,
    SEASONAL_CARNIVAL,
    SEASONAL_CELTIC_SPRING,
    SEASONAL_SPRING,
    SEASONAL_SUMMER,
    SEASONAL_SUMMER_SOLSTICE,
    SEASONAL_LATE_SUMMER_RESET,
    SEASONAL_AUTUMN,
    SEASONAL_HALLOWEEN,

    // Fallback
    FALLBACK,
}

@Immutable
data class MixSleeveSpec(
    val motif: MixMotif,
    val gradientStart: Color,
    val gradientMid: Color,
    val gradientEnd: Color,
    val gradientMidStop: Float,
    val borderColor: Color,
    val pillBackground: Color,
    val pillForeground: Color,
    val decadeWatermark: String? = null,
    val watermarkColor: Color = Color.Transparent,
)

internal fun normalizeMixSlug(slug: String): String {
    val lowered = slug.trim().lowercase(Locale.ROOT)
    val stripped = when {
        lowered.startsWith("mix.seasonal.") -> lowered.removePrefix("mix.seasonal.")
        lowered.startsWith("mix.moment.") -> lowered.removePrefix("mix.moment.")
        lowered.startsWith("mix.rolling.") -> lowered.removePrefix("mix.rolling.")
        lowered.startsWith("mix.custom.") -> lowered.removePrefix("mix.custom.")
        else -> lowered
    }
    return stripped.replace('-', '_')
}

/**
 * Matches two mix slugs across prefixes, casing, hyphenation, and canonical motif aliases
 * (e.g. `mix.rolling.BALANCED` vs `weekly_radar`, `christmas` vs `winter_holiday`).
 */
internal fun isActiveMixSlug(activeMixSlug: String?, targetSlug: String?): Boolean {
    val a = activeMixSlug?.trim()?.takeIf { it.isNotEmpty() }?.let(::normalizeMixSlug) ?: return false
    val b = targetSlug?.trim()?.takeIf { it.isNotEmpty() }?.let(::normalizeMixSlug) ?: return false
    if (a == b) return true
    val motifA = mixSleeveSpecFor(a).motif
    return motifA != MixMotif.FALLBACK && motifA == mixSleeveSpecFor(b).motif
}

internal fun formatMixSleeveTag(mix: ContextualMixUi): String {
    val slug = normalizeMixSlug(mix.slug)
    val kind = mix.kind.trim().lowercase(Locale.ROOT)
    return when {
        mix.isSpecialtyTasteIsland -> "SPECIALTY"
        mix.isTasteIsland -> "DAILY MIX"
        slug == "decade_80s" -> "1980S"
        slug == "decade_90s" -> "1990S"
        slug == "decade_2000s" -> "2000S"
        slug == "forgotten_gems" -> "VAULT"
        slug == "fresh_arrivals" -> "NEW"
        slug == "friday_night" -> "WEEKEND"
        slug == "sunday_morning" -> "SUNDAY"
        mix.offlinePriority -> "OFFLINE PRIORITY"
        kind == "seasonal" -> "SEASONAL"
        kind == "rolling" -> "ROLLING"
        kind == "moment" -> "MOMENT"
        else -> "MIX"
    }
}

internal fun mixSleeveSpecFor(slug: String): MixSleeveSpec = when (normalizeMixSlug(slug)) {
    // --- Weather (4) ---
    "rainy_day" -> MixSleeveSpec(
        motif = MixMotif.RAINY_DAY,
        gradientStart = Color(0xFF0E213D),
        gradientMid = Color(0xFF161836),
        gradientEnd = Color(0xFF110921),
        gradientMidStop = 0.52f,
        borderColor = Color(0x427DB9FF),
        pillBackground = Color(0x247DB9FF),
        pillForeground = Color(0xFF93C5FD),
    )

    "snow_day" -> MixSleeveSpec(
        motif = MixMotif.SNOW_DAY,
        gradientStart = Color(0xFF15263A),
        gradientMid = Color(0xFF1C1A38),
        gradientEnd = Color(0xFF130B24),
        gradientMidStop = 0.56f,
        borderColor = Color(0x47BAE6FD),
        pillBackground = Color(0x24E0F2FE),
        pillForeground = Color(0xFFBAE6FD),
    )

    "storm_night" -> MixSleeveSpec(
        motif = MixMotif.STORM_NIGHT,
        gradientStart = Color(0xFF0D0A1F),
        gradientMid = Color(0xFF19133A),
        gradientEnd = Color(0xFF0E172E),
        gradientMidStop = 0.48f,
        borderColor = Color(0x4DA78BFA),
        pillBackground = Color(0x29A78BFA),
        pillForeground = Color(0xFFC4B5FD),
    )

    "sunny_day" -> MixSleeveSpec(
        motif = MixMotif.SUNNY_DAY,
        gradientStart = Color(0xFF3C1E14),
        gradientMid = Color(0xFF2A1328),
        gradientEnd = Color(0xFF160922),
        gradientMidStop = 0.56f,
        borderColor = Color(0x4DFBBF24),
        pillBackground = Color(0x26FBBF24),
        pillForeground = Color(0xFFFCD34D),
    )

    // --- Moments & Weekdays (8) ---
    "drive", "drive_mix" -> MixSleeveSpec(
        motif = MixMotif.DRIVE,
        gradientStart = Color(0xFF121C2E),
        gradientMid = Color(0xFF1B0E30),
        gradientEnd = Color(0xFF120720),
        gradientMidStop = 0.58f,
        borderColor = Color(0x3833FFB0),
        pillBackground = Color(0x1F00FF9D),
        pillForeground = Color(0xFF33FFB0),
    )

    "evening_unwind" -> MixSleeveSpec(
        motif = MixMotif.EVENING_UNWIND,
        gradientStart = Color(0xFF2D1426),
        gradientMid = Color(0xFF1D0D2D),
        gradientEnd = Color(0xFF120720),
        gradientMidStop = 0.55f,
        borderColor = Color(0x3DFB923C),
        pillBackground = Color(0x24FB923C),
        pillForeground = Color(0xFFFDBA74),
    )

    "friday_night" -> MixSleeveSpec(
        motif = MixMotif.FRIDAY_NIGHT,
        gradientStart = Color(0xFF2D0D3D),
        gradientMid = Color(0xFF1D0C35),
        gradientEnd = Color(0xFF110722),
        gradientMidStop = 0.55f,
        borderColor = Color(0x47F472F4),
        pillBackground = Color(0x24FF00FF),
        pillForeground = Color(0xFFF472F4),
    )

    "morning" -> MixSleeveSpec(
        motif = MixMotif.MORNING,
        gradientStart = Color(0xFF341926),
        gradientMid = Color(0xFF221030),
        gradientEnd = Color(0xFF120820),
        gradientMidStop = 0.56f,
        borderColor = Color(0x42FDA4AF),
        pillBackground = Color(0x24FB9278),
        pillForeground = Color(0xFFFDA4AF),
    )

    "focus" -> MixSleeveSpec(
        motif = MixMotif.FOCUS,
        gradientStart = Color(0xFF0F2034),
        gradientMid = Color(0xFF151434),
        gradientEnd = Color(0xFF100820),
        gradientMidStop = 0.55f,
        borderColor = Color(0x3D2DD4BF),
        pillBackground = Color(0x212DD4BF),
        pillForeground = Color(0xFF5EEAD4),
    )

    "dinner_groove" -> MixSleeveSpec(
        motif = MixMotif.DINNER_GROOVE,
        gradientStart = Color(0xFF341322),
        gradientMid = Color(0xFF220E2E),
        gradientEnd = Color(0xFF130820),
        gradientMidStop = 0.56f,
        borderColor = Color(0x42F59E0B),
        pillBackground = Color(0x24F59E0B),
        pillForeground = Color(0xFFFBBF24),
    )

    "late_night" -> MixSleeveSpec(
        motif = MixMotif.LATE_NIGHT,
        gradientStart = Color(0xFF230D38),
        gradientMid = Color(0xFF160A2C),
        gradientEnd = Color(0xFF0C051A),
        gradientMidStop = 0.52f,
        borderColor = Color(0x42C084FC),
        pillBackground = Color(0x24C084FC),
        pillForeground = Color(0xFFD8B4FE),
    )

    "sunday_morning" -> MixSleeveSpec(
        motif = MixMotif.SUNDAY_MORNING,
        gradientStart = Color(0xFF2E1B16),
        gradientMid = Color(0xFF1E1129),
        gradientEnd = Color(0xFF120820),
        gradientMidStop = 0.58f,
        borderColor = Color(0x40FBBF78),
        pillBackground = Color(0x24FBBF78),
        pillForeground = Color(0xFFFED7AA),
    )

    // --- Collection & Decades (5) ---
    "forgotten_gems" -> MixSleeveSpec(
        motif = MixMotif.FORGOTTEN_GEMS,
        gradientStart = Color(0xFF2D1E17),
        gradientMid = Color(0xFF1C1028),
        gradientEnd = Color(0xFF140920),
        gradientMidStop = 0.64f,
        borderColor = Color(0x42FFD166),
        pillBackground = Color(0x24FFD166),
        pillForeground = Color(0xFFFFD166),
    )

    "fresh_arrivals" -> MixSleeveSpec(
        motif = MixMotif.FRESH_ARRIVALS,
        gradientStart = Color(0xFF0D2825),
        gradientMid = Color(0xFF15102B),
        gradientEnd = Color(0xFF110820),
        gradientMidStop = 0.64f,
        borderColor = Color(0x4233FFB0),
        pillBackground = Color(0x2400FF9D),
        pillForeground = Color(0xFF33FFB0),
    )

    "decade_80s" -> MixSleeveSpec(
        motif = MixMotif.DECADE_80S,
        gradientStart = Color(0xFF32103D),
        gradientMid = Color(0xFF1A1038),
        gradientEnd = Color(0xFF0F162E),
        gradientMidStop = 0.56f,
        borderColor = Color(0x42F472F4),
        pillBackground = Color(0x24F472F4),
        pillForeground = Color(0xFFF472F4),
        decadeWatermark = "80s",
        watermarkColor = Color(0x33F472F4),
    )

    "decade_90s" -> MixSleeveSpec(
        motif = MixMotif.DECADE_90S,
        gradientStart = Color(0xFF2A181E),
        gradientMid = Color(0xFF1D1228),
        gradientEnd = Color(0xFF13091F),
        gradientMidStop = 0.62f,
        borderColor = Color(0x42FB7185),
        pillBackground = Color(0x24FB7185),
        pillForeground = Color(0xFFFDA4AF),
        decadeWatermark = "90s",
        watermarkColor = Color(0x33FDA4AF),
    )

    "decade_2000s" -> MixSleeveSpec(
        motif = MixMotif.DECADE_2000S,
        gradientStart = Color(0xFF13233E),
        gradientMid = Color(0xFF1A1236),
        gradientEnd = Color(0xFF130922),
        gradientMidStop = 0.58f,
        borderColor = Color(0x427DD3FC),
        pillBackground = Color(0x2438BDF8),
        pillForeground = Color(0xFF7DD3FC),
        decadeWatermark = "00s",
        watermarkColor = Color(0x337DD3FC),
    )

    // --- Rolling (3) ---
    "conservative", "comfort" -> MixSleeveSpec(
        motif = MixMotif.ROLLING_COMFORT,
        gradientStart = Color(0xFF122826),
        gradientMid = Color(0xFF16112D),
        gradientEnd = Color(0xFF110820),
        gradientMidStop = 0.62f,
        borderColor = Color(0x4033FFB0),
        pillBackground = Color(0x2100FF9D),
        pillForeground = Color(0xFF33FFB0),
    )

    "balanced", "weekly_radar" -> MixSleeveSpec(
        motif = MixMotif.ROLLING_RADAR,
        gradientStart = Color(0xFF271238),
        gradientMid = Color(0xFF190F32),
        gradientEnd = Color(0xFF101628),
        gradientMidStop = 0.58f,
        borderColor = Color(0x40F472F4),
        pillBackground = Color(0x24F472F4),
        pillForeground = Color(0xFFF472F4),
    )

    "adventurous", "deep_cuts" -> MixSleeveSpec(
        motif = MixMotif.ROLLING_DEEP_CUTS,
        gradientStart = Color(0xFF2F1038),
        gradientMid = Color(0xFF1C0C34),
        gradientEnd = Color(0xFF110722),
        gradientMidStop = 0.58f,
        borderColor = Color(0x47E879F9),
        pillBackground = Color(0x26E879F9),
        pillForeground = Color(0xFFF0ABFC),
    )

    // --- Seasonals (13) ---
    "winter_holiday", "noel", "christmas" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_WINTER_HOLIDAY,
        gradientStart = Color(0xFF2C1220),
        gradientMid = Color(0xFF181A2E),
        gradientEnd = Color(0xFF0F1920),
        gradientMidStop = 0.55f,
        borderColor = Color(0x47FFD166),
        pillBackground = Color(0x24FFD166),
        pillForeground = Color(0xFFFFD166),
    )

    "new_years_eve", "nye" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_NEW_YEARS_EVE,
        gradientStart = Color(0xFF2A1834),
        gradientMid = Color(0xFF1A0F32),
        gradientEnd = Color(0xFF110720),
        gradientMidStop = 0.56f,
        borderColor = Color(0x47FDE047),
        pillBackground = Color(0x24FDE047),
        pillForeground = Color(0xFFFDE047),
    )

    "cozy_winter" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_COZY_WINTER,
        gradientStart = Color(0xFF2A191A),
        gradientMid = Color(0xFF1A1530),
        gradientEnd = Color(0xFF110922),
        gradientMidStop = 0.56f,
        borderColor = Color(0x42FBBF92),
        pillBackground = Color(0x24FBBF92),
        pillForeground = Color(0xFFFDBA74),
    )

    "lunar_new_year" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_LUNAR_NEW_YEAR,
        gradientStart = Color(0xFF3A111C),
        gradientMid = Color(0xFF240E2A),
        gradientEnd = Color(0xFF13071E),
        gradientMidStop = 0.58f,
        borderColor = Color(0x4DFBBF24),
        pillBackground = Color(0x29FB7185),
        pillForeground = Color(0xFFFDA4AF),
    )

    "valentines" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_VALENTINES,
        gradientStart = Color(0xFF381028),
        gradientMid = Color(0xFF230D2F),
        gradientEnd = Color(0xFF130720),
        gradientMidStop = 0.56f,
        borderColor = Color(0x47F472B6),
        pillBackground = Color(0x24F472B6),
        pillForeground = Color(0xFFF9A8D4),
    )

    "carnival" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_CARNIVAL,
        gradientStart = Color(0xFF2D1438),
        gradientMid = Color(0xFF1B1838),
        gradientEnd = Color(0xFF0F2128),
        gradientMidStop = 0.52f,
        borderColor = Color(0x47FACC15),
        pillBackground = Color(0x24FACC15),
        pillForeground = Color(0xFFFDE047),
    )

    "celtic_spring" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_CELTIC_SPRING,
        gradientStart = Color(0xFF0D2B22),
        gradientMid = Color(0xFF131B30),
        gradientEnd = Color(0xFF100920),
        gradientMidStop = 0.56f,
        borderColor = Color(0x4734D399),
        pillBackground = Color(0x2434D399),
        pillForeground = Color(0xFF6EE7B7),
    )

    "spring" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_SPRING,
        gradientStart = Color(0xFF172A28),
        gradientMid = Color(0xFF211433),
        gradientEnd = Color(0xFF130822),
        gradientMidStop = 0.56f,
        borderColor = Color(0x426EE7B7),
        pillBackground = Color(0x246EE7B7),
        pillForeground = Color(0xFF6EE7B7),
    )

    "summer" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_SUMMER,
        gradientStart = Color(0xFF3A1D16),
        gradientMid = Color(0xFF26122C),
        gradientEnd = Color(0xFF130922),
        gradientMidStop = 0.56f,
        borderColor = Color(0x47FB923C),
        pillBackground = Color(0x26FB923C),
        pillForeground = Color(0xFFFDBA74),
    )

    "summer_solstice" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_SUMMER_SOLSTICE,
        gradientStart = Color(0xFF3A2114),
        gradientMid = Color(0xFF281332),
        gradientEnd = Color(0xFF140822),
        gradientMidStop = 0.54f,
        borderColor = Color(0x47FDE047),
        pillBackground = Color(0x24FDE047),
        pillForeground = Color(0xFFFDE047),
    )

    "late_summer_reset" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_LATE_SUMMER_RESET,
        gradientStart = Color(0xFF2F1728),
        gradientMid = Color(0xFF1D1234),
        gradientEnd = Color(0xFF120820),
        gradientMidStop = 0.56f,
        borderColor = Color(0x40F472B6),
        pillBackground = Color(0x24E879F9),
        pillForeground = Color(0xFFF0ABFC),
    )

    "autumn" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_AUTUMN,
        gradientStart = Color(0xFF331914),
        gradientMid = Color(0xFF221128),
        gradientEnd = Color(0xFF130820),
        gradientMidStop = 0.56f,
        borderColor = Color(0x47F59E0B),
        pillBackground = Color(0x24F59E0B),
        pillForeground = Color(0xFFFBBF24),
    )

    "halloween" -> MixSleeveSpec(
        motif = MixMotif.SEASONAL_HALLOWEEN,
        gradientStart = Color(0xFF250E33),
        gradientMid = Color(0xFF1A0B28),
        gradientEnd = Color(0xFF170D16),
        gradientMidStop = 0.54f,
        borderColor = Color(0x47F97316),
        pillBackground = Color(0x26F97316),
        pillForeground = Color(0xFFFB923C),
    )

    // --- Daily Mixes (Core 1..6 + Specialty Musicals / Holiday / Kids) ---
    "taste_island_core_1" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF391254),
        gradientMid = Color(0xFF21103C),
        gradientEnd = Color(0xFF120822),
        gradientMidStop = 0.54f,
        borderColor = Color(0x47F472F4),
        pillBackground = Color(0x26FF00FF),
        pillForeground = Color(0xFFF472F4),
    )

    "taste_island_core_2" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF0E3331),
        gradientMid = Color(0xFF151936),
        gradientEnd = Color(0xFF100820),
        gradientMidStop = 0.56f,
        borderColor = Color(0x4233FFB0),
        pillBackground = Color(0x2400FF9D),
        pillForeground = Color(0xFF33FFB0),
    )

    "taste_island_core_3" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF3D2114),
        gradientMid = Color(0xFF261230),
        gradientEnd = Color(0xFF130820),
        gradientMidStop = 0.56f,
        borderColor = Color(0x47FFD166),
        pillBackground = Color(0x24FFD166),
        pillForeground = Color(0xFFFFD166),
    )

    "taste_island_core_4" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF112945),
        gradientMid = Color(0xFF18143A),
        gradientEnd = Color(0xFF100822),
        gradientMidStop = 0.55f,
        borderColor = Color(0x457DD3FC),
        pillBackground = Color(0x2438BDF8),
        pillForeground = Color(0xFF7DD3FC),
    )

    "taste_island_core_5" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF3D132B),
        gradientMid = Color(0xFF230F32),
        gradientEnd = Color(0xFF120820),
        gradientMidStop = 0.55f,
        borderColor = Color(0x47FF668C),
        pillBackground = Color(0x26FF668C),
        pillForeground = Color(0xFFFF85A3),
    )

    "taste_island_core_6" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF26174A),
        gradientMid = Color(0xFF19123B),
        gradientEnd = Color(0xFF100822),
        gradientMidStop = 0.55f,
        borderColor = Color(0x47C084FC),
        pillBackground = Color(0x24C084FC),
        pillForeground = Color(0xFFD8B4FE),
    )

    "taste_island_specialty_musical" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF421226),
        gradientMid = Color(0xFF291130),
        gradientEnd = Color(0xFF140820),
        gradientMidStop = 0.56f,
        borderColor = Color(0x4DFBBF24),
        pillBackground = Color(0x26FBBF24),
        pillForeground = Color(0xFFFDE047),
    )

    "taste_island_specialty_holiday" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF143428),
        gradientMid = Color(0xFF24162E),
        gradientEnd = Color(0xFF130920),
        gradientMidStop = 0.55f,
        borderColor = Color(0x47FFD166),
        pillBackground = Color(0x24FFD166),
        pillForeground = Color(0xFFFFD166),
    )

    "taste_island_specialty_kids" -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF142D42),
        gradientMid = Color(0xFF1E193E),
        gradientEnd = Color(0xFF130922),
        gradientMidStop = 0.55f,
        borderColor = Color(0x476EE7B7),
        pillBackground = Color(0x2434D399),
        pillForeground = Color(0xFF6EE7B7),
    )

    // --- Fallback (Midnight Studio violet-accent wash) ---
    else -> MixSleeveSpec(
        motif = MixMotif.FALLBACK,
        gradientStart = Color(0xFF24103A),
        gradientMid = Color(0xFF190C2E),
        gradientEnd = Color(0xFF110720),
        gradientMidStop = 0.56f,
        borderColor = Color(0x38D8C2F5),
        pillBackground = Color(0x24F472F4),
        pillForeground = Color(0xFFF472F4),
    )
}

internal fun mixSleeveSpecFor(slug: String, accentOverride: String?): MixSleeveSpec {
    val base = mixSleeveSpecFor(slug)
    val token = accentOverride?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() } ?: return base
    return when (token) {
        "leaf", "mint" -> base.copy(
            gradientStart = Color(0xFF0D2B24),
            gradientMid = Color(0xFF151430),
            gradientEnd = Color(0xFF100820),
            gradientMidStop = 0.56f,
            borderColor = Color(0x6600E58D),
            pillBackground = Color(0x2600E58D),
            pillForeground = Color(0xFF00E58D),
        )
        "accent", "magenta" -> base.copy(
            gradientStart = Color(0xFF32103D),
            gradientMid = Color(0xFF1E0C35),
            gradientEnd = Color(0xFF110722),
            gradientMidStop = 0.56f,
            borderColor = Color(0x66F472F4),
            pillBackground = Color(0x26F472F4),
            pillForeground = Color(0xFFF472F4),
        )
        "gold", "amber" -> base.copy(
            gradientStart = Color(0xFF342113),
            gradientMid = Color(0xFF22112A),
            gradientEnd = Color(0xFF130820),
            gradientMidStop = 0.56f,
            borderColor = Color(0x66FFD166),
            pillBackground = Color(0x26FFD166),
            pillForeground = Color(0xFFFFD166),
        )
        "sky" -> base.copy(
            gradientStart = Color(0xFF10253F),
            gradientMid = Color(0xFF171538),
            gradientEnd = Color(0xFF110921),
            gradientMidStop = 0.56f,
            borderColor = Color(0x667DD3FC),
            pillBackground = Color(0x267DD3FC),
            pillForeground = Color(0xFF7DD3FC),
        )
        "coral" -> base.copy(
            gradientStart = Color(0xFF361522),
            gradientMid = Color(0xFF220E2E),
            gradientEnd = Color(0xFF130820),
            gradientMidStop = 0.56f,
            borderColor = Color(0x66FB7185),
            pillBackground = Color(0x26FB7185),
            pillForeground = Color(0xFFFB7185),
        )
        else -> base
    }
}

@Composable
fun rememberIsReducedMotionEnabled(): Boolean {
    val context = LocalContext.current
    val readScale = remember(context) {
        {
            runCatching {
                Settings.Global.getFloat(
                    context.contentResolver,
                    Settings.Global.ANIMATOR_DURATION_SCALE,
                    1f,
                ) == 0f
            }.getOrDefault(false)
        }
    }
    val reduced = remember(context) { mutableStateOf(readScale()) }
    DisposableEffect(context) {
        val resolver = context.contentResolver
        val uri = runCatching {
            Settings.Global.getUriFor(Settings.Global.ANIMATOR_DURATION_SCALE)
        }.getOrNull()
        val observer = if (uri != null) {
            object : ContentObserver(Handler(Looper.getMainLooper())) {
                override fun onChange(selfChange: Boolean) {
                    reduced.value = readScale()
                }
            }
        } else {
            null
        }
        if (uri != null && observer != null) {
            runCatching { resolver.registerContentObserver(uri, false, observer) }
        }
        onDispose {
            if (observer != null) {
                runCatching { resolver.unregisterContentObserver(observer) }
            }
        }
    }
    return reduced.value
}

@Composable
fun MixSleeveBackdrop(
    slug: String,
    modifier: Modifier = Modifier,
    layout: MixSleeveLayout = MixSleeveLayout.WIDE,
    isActive: Boolean = false,
    accentOverride: String? = null,
) {
    val spec = remember(slug, accentOverride) { mixSleeveSpecFor(slug, accentOverride) }
    val hasCustomAccent = !accentOverride.isNullOrBlank()
    val reducedMotion = rememberIsReducedMotionEnabled()
    val shouldAnimate = isAnimationAllowed(isActive = isActive, reducedMotion = reducedMotion)
    val elapsedMsState = remember(spec.motif, layout) { mutableLongStateOf(0L) }
    val animScratch = remember { MixSleeveAnimScratch() }
    val textMeasurer = rememberTextMeasurer()
    val density = LocalDensity.current

    LaunchedEffect(reducedMotion) {
        if (reducedMotion) {
            elapsedMsState.longValue = 0L
        }
    }

    if (shouldAnimate) {
        val lifecycleOwner = LocalLifecycleOwner.current
        LaunchedEffect(spec.motif, layout, lifecycleOwner) {
            lifecycleOwner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                var startNanos = Long.MIN_VALUE
                val baseMs = elapsedMsState.longValue
                while (true) {
                    withFrameNanos { frameNanos ->
                        if (startNanos == Long.MIN_VALUE) {
                            startNanos = frameNanos
                        }
                        elapsedMsState.longValue = baseMs + (frameNanos - startNanos) / 1_000_000L
                    }
                }
            }
        }
    }

    Box(modifier = modifier.clipToBounds()) {
        Spacer(
            modifier = Modifier
                .fillMaxSize()
                .drawWithCache {
                    if (size.width <= 0f || size.height <= 0f) {
                        return@drawWithCache onDrawBehind {}
                    }
                    val baseBrush = Brush.linearGradient(
                        colorStops = arrayOf(
                            0f to spec.gradientStart,
                            spec.gradientMidStop to spec.gradientMid,
                            1f to spec.gradientEnd,
                        ),
                        start = Offset.Zero,
                        end = Offset(size.width, size.height),
                    )
                    val customAccentGlow = if (hasCustomAccent) {
                        Brush.radialGradient(
                            colors = listOf(
                                spec.pillForeground.copy(alpha = 0.34f),
                                spec.pillForeground.copy(alpha = 0.08f),
                                Color.Transparent,
                            ),
                            center = Offset(size.width * 0.25f, size.height * 0.22f),
                            radius = maxOf(size.width, size.height) * 0.92f,
                        )
                    } else {
                        null
                    }
                    val isSquare = layout == MixSleeveLayout.SQUARE
                    val watermarkLabel = spec.decadeWatermark
                    val watermarkLayout = watermarkLabel?.let { label ->
                        val fontSizeSp = with(density) {
                            val fontSizePx = if (isSquare) {
                                (minOf(size.width, size.height) * (92f / 260f)).coerceAtLeast(10f)
                            } else {
                                (size.height * (68f / 164f)).coerceAtLeast(10f)
                            }
                            fontSizePx.toSp()
                        }
                        textMeasurer.measure(
                            text = label,
                            style = TextStyle(
                                fontFamily = SpaceGroteskFamily,
                                fontWeight = FontWeight.Bold,
                                fontSize = fontSizeSp,
                                lineHeight = fontSizeSp,
                                letterSpacing = (-0.045).em,
                                fontFeatureSettings = "lnum, tnum",
                            ),
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                    val watermarkTopLeft = if (watermarkLayout != null) {
                        if (isSquare) {
                            Offset(
                                x = (size.width - watermarkLayout.size.width) * 0.5f,
                                y = (size.height - watermarkLayout.size.height) * 0.5f,
                            )
                        } else {
                            Offset(
                                x = size.width - (size.height * (12f / 164f)) - watermarkLayout.size.width,
                                y = size.height * (40f / 164f),
                            )
                        }
                    } else {
                        Offset.Zero
                    }

                    val animCache = MixSleeveSizeCache(
                        motif = spec.motif,
                        layout = layout,
                        width = size.width,
                        height = size.height,
                    )
                    onDrawBehind {
                        val elapsedMs = elapsedMsState.longValue
                        drawRect(brush = baseBrush)
                        if (customAccentGlow != null) {
                            drawRect(brush = customAccentGlow)
                        }
                        drawAnimatedMixMotif(
                            cache = animCache,
                            elapsedMs = elapsedMs,
                            scratch = animScratch,
                        )
                        if (watermarkLayout != null) {
                            val foilBrush = buildDecadeFoilBrush(
                                motif = spec.motif,
                                canvasW = size.width,
                                canvasH = size.height,
                                textTopLeft = watermarkTopLeft,
                                isSquare = isSquare,
                                elapsedMs = elapsedMs,
                                restBrush = animCache.decadeRestBrush,
                            )
                            drawText(
                                textLayoutResult = watermarkLayout,
                                brush = foilBrush,
                                topLeft = watermarkTopLeft,
                                alpha = 1f,
                            )
                        }
                    }
                },
        )
    }
}

@Composable
fun MixSleeveCard(
    mix: ContextualMixUi,
    layout: MixSleeveLayout,
    onOpenDetail: () -> Unit,
    onPlayClick: () -> Unit,
    modifier: Modifier = Modifier,
    isActive: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val spec = remember(mix.slug) { mixSleeveSpecFor(mix.slug) }
    val mixTitle = mix.localizedMixTitle()
    val tag = localizedMixSleeveTag(mix)
    val preparingLabel = mix.localizedPreparationStatusLabel()
    val compactPillLabel = mix.localizedCompactPreparationPillLabel()
    val isActivelyPreparing = mix.isActivelyPreparing
    val isQueued = mix.isQueued
    val isPreparingEmpty = mix.isPreparing && mix.trackCount == 0
    val metaLine = localizedMixSleeveMeta(mix, compact = layout == MixSleeveLayout.SQUARE)
    val scrimBrush = remember(layout) {
        if (layout == MixSleeveLayout.WIDE) {
            Brush.horizontalGradient(
                colorStops = arrayOf(
                    0.0f to Color(0x8F0B0414),
                    0.56f to Color(0x3D0B0414),
                    1.0f to Color(0x0A0B0414),
                ),
            )
        } else {
            Brush.verticalGradient(
                colorStops = arrayOf(
                    0.0f to Color(0x140B0414),
                    0.48f to Color(0x380B0414),
                    1.0f to Color(0xAD0B0414),
                ),
            )
        }
    }
    val cardShape = RoundedCornerShape(14.dp)
    val sizeModifier = when (layout) {
        MixSleeveLayout.WIDE -> Modifier
            .width(272.dp)
            .height(168.dp)

        MixSleeveLayout.SQUARE -> Modifier
            .width(172.dp)
            .height(188.dp)
    }
    val borderStroke = if (isActive) {
        BorderStroke(1.5.dp, spec.pillForeground.copy(alpha = 0.72f))
    } else {
        BorderStroke(1.dp, spec.borderColor)
    }

    Surface(
        onClick = onOpenDetail,
        shape = cardShape,
        color = spec.gradientEnd,
        border = borderStroke,
        modifier = modifier.then(sizeModifier),
    ) {
        Box(modifier = Modifier.fillMaxSize()) {
            MixSleeveBackdrop(
                slug = mix.slug,
                layout = layout,
                isActive = isActive,
                modifier = Modifier.matchParentSize(),
            )

            // Subtle directional scrim to guarantee crisp text contrast over every palette
            Box(
                modifier = Modifier
                    .matchParentSize()
                    .background(scrimBrush),
            )

            when (layout) {
                MixSleeveLayout.WIDE -> {
                    Column(
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(start = 16.dp, top = 10.dp, end = 10.dp, bottom = 16.dp),
                        verticalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                modifier = Modifier.weight(1f),
                                contentAlignment = Alignment.CenterStart,
                            ) {
                                if (compactPillLabel != null) {
                                    Row(
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        MixSleeveTagPill(
                                            text = tag,
                                            background = spec.pillBackground,
                                            foreground = spec.pillForeground,
                                            border = spec.borderColor,
                                        )
                                        PreparingStatusChip(
                                            label = compactPillLabel,
                                            isActive = isActivelyPreparing,
                                            isQueued = isQueued,
                                            compact = true,
                                            containerColor = Color(0xCC1E0A33),
                                            modifier = Modifier.weight(1f, fill = false),
                                        )
                                    }
                                } else {
                                    MixSleeveTagPill(
                                        text = tag,
                                        background = spec.pillBackground,
                                        foreground = spec.pillForeground,
                                        border = spec.borderColor,
                                    )
                                }
                            }
                            if (isPreparingEmpty) {
                                val pendingCd = compactPillLabel
                                    ?: stringResource(org.soulbeet.app.R.string.android_mix_prep_pending)
                                Box(
                                    modifier = Modifier
                                        .size(48.dp)
                                        .clip(CircleShape)
                                        .clickable(role = Role.Button, onClick = onOpenDetail)
                                        .semantics {
                                            contentDescription = pendingCd
                                        },
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Surface(
                                        shape = CircleShape,
                                        color = Color(0xCC1E0A33),
                                        border = BorderStroke(
                                            1.dp,
                                            if (isActivelyPreparing || isQueued) {
                                                colors.accentText.copy(alpha = 0.5f)
                                            } else {
                                                colors.borderDefault
                                            },
                                        ),
                                        modifier = Modifier.size(36.dp),
                                    ) {
                                        Box(contentAlignment = Alignment.Center) {
                                            if (isActivelyPreparing) {
                                                CircularProgressIndicator(
                                                    color = colors.accentText,
                                                    trackColor = colors.surfaceHighest,
                                                    strokeWidth = 2.dp,
                                                    modifier = Modifier.size(16.dp),
                                                )
                                            } else {
                                                Icon(
                                                    imageVector = Icons.Rounded.Schedule,
                                                    contentDescription = null,
                                                    tint = if (isQueued) colors.accentText else colors.textMuted,
                                                    modifier = Modifier.size(18.dp),
                                                )
                                            }
                                        }
                                    }
                                }
                            } else {
                                Box(
                                    modifier = Modifier
                                        .size(48.dp)
                                        .clip(CircleShape)
                                        .clickable(role = Role.Button, onClick = onPlayClick),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Surface(
                                        shape = CircleShape,
                                        color = colors.leafSolid,
                                        modifier = Modifier.size(36.dp),
                                    ) {
                                        Box(contentAlignment = Alignment.Center) {
                                            Icon(
                                                imageVector = Icons.Filled.PlayArrow,
                                                contentDescription = stringResource(org.soulbeet.app.R.string.android_common_play_item_cd, mixTitle),
                                                tint = colors.leafInk,
                                                modifier = Modifier.size(20.dp),
                                            )
                                        }
                                    }
                                }
                            }
                        }

                        Column(
                            modifier = Modifier.fillMaxWidth(0.68f),
                            verticalArrangement = Arrangement.spacedBy(3.dp),
                        ) {
                            Text(
                                text = mixTitle,
                                style = type.titleMd.copy(fontWeight = FontWeight.Bold),
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = mix.subtitle,
                                style = type.bodySm.copy(lineHeight = 16.5.sp),
                                color = Color(0xCCEBE4F6),
                                minLines = 2,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }

                        Text(
                            text = metaLine,
                            style = type.monoXs,
                            color = Color(0xB3D8C2F5),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }

                MixSleeveLayout.SQUARE -> {
                    Column(
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(start = 14.dp, top = 6.dp, end = 6.dp, bottom = 14.dp),
                        verticalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                modifier = Modifier.weight(1f),
                                contentAlignment = Alignment.CenterStart,
                            ) {
                                if (compactPillLabel != null) {
                                    PreparingStatusChip(
                                        label = compactPillLabel,
                                        isActive = isActivelyPreparing,
                                        isQueued = isQueued,
                                        compact = true,
                                        containerColor = Color(0xCC1E0A33),
                                    )
                                } else {
                                    MixSleeveTagPill(
                                        text = tag,
                                        background = spec.pillBackground,
                                        foreground = spec.pillForeground,
                                        border = spec.borderColor,
                                    )
                                }
                            }
                            if (isPreparingEmpty) {
                                val pendingCd = compactPillLabel
                                    ?: stringResource(org.soulbeet.app.R.string.android_mix_prep_pending)
                                Box(
                                    modifier = Modifier
                                        .size(48.dp)
                                        .clip(CircleShape)
                                        .clickable(role = Role.Button, onClick = onOpenDetail)
                                        .semantics {
                                            contentDescription = pendingCd
                                        },
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Surface(
                                        shape = CircleShape,
                                        color = Color(0xCC1E0A33),
                                        border = BorderStroke(
                                            1.dp,
                                            if (isActivelyPreparing || isQueued) {
                                                colors.accentText.copy(alpha = 0.5f)
                                            } else {
                                                colors.borderDefault
                                            },
                                        ),
                                        modifier = Modifier.size(32.dp),
                                    ) {
                                        Box(contentAlignment = Alignment.Center) {
                                            if (isActivelyPreparing) {
                                                CircularProgressIndicator(
                                                    color = colors.accentText,
                                                    trackColor = colors.surfaceHighest,
                                                    strokeWidth = 2.dp,
                                                    modifier = Modifier.size(16.dp),
                                                )
                                            } else {
                                                Icon(
                                                    imageVector = Icons.Rounded.Schedule,
                                                    contentDescription = null,
                                                    tint = if (isQueued) colors.accentText else colors.textMuted,
                                                    modifier = Modifier.size(16.dp),
                                                )
                                            }
                                        }
                                    }
                                }
                            } else {
                                Box(
                                    modifier = Modifier
                                        .size(48.dp)
                                        .clip(CircleShape)
                                        .clickable(role = Role.Button, onClick = onPlayClick),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Surface(
                                        shape = CircleShape,
                                        color = colors.leafSolid,
                                        modifier = Modifier.size(32.dp),
                                    ) {
                                        Box(contentAlignment = Alignment.Center) {
                                            Icon(
                                                imageVector = Icons.Filled.PlayArrow,
                                                contentDescription = stringResource(org.soulbeet.app.R.string.android_common_play_item_cd, mixTitle),
                                                tint = colors.leafInk,
                                                modifier = Modifier.size(18.dp),
                                            )
                                        }
                                    }
                                }
                            }
                        }

                        Spacer(modifier = Modifier.weight(1f))

                        Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                            Text(
                                text = mixTitle,
                                style = TextStyle(
                                    fontFamily = SpaceGroteskFamily,
                                    fontWeight = FontWeight.Bold,
                                    fontSize = 16.sp,
                                    lineHeight = 19.sp,
                                    letterSpacing = (-0.02).em,
                                ),
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = mix.subtitle,
                                style = TextStyle(
                                    fontFamily = SpaceGroteskFamily,
                                    fontWeight = FontWeight.Normal,
                                    fontSize = 11.5.sp,
                                    lineHeight = 15.sp,
                                ),
                                color = Color(0xCCEBE4F6),
                                minLines = 2,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Spacer(modifier = Modifier.height(3.dp))
                            Text(
                                text = metaLine,
                                style = type.monoXs.copy(fontSize = 10.sp),
                                color = Color(0xB3D8C2F5),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MixSleeveTagPill(
    text: String,
    background: Color,
    foreground: Color,
    border: Color,
    modifier: Modifier = Modifier,
) {
    val type = LocalSoulbeetTypography.current
    Surface(
        modifier = modifier,
        color = background,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, border),
    ) {
        Text(
            text = text,
            style = type.monoXs.copy(fontSize = 10.sp, lineHeight = 12.sp),
            color = foreground,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
        )
    }
}

internal fun formatMixSleeveMeta(mix: ContextualMixUi, compact: Boolean): String {
    if (mix.trackCount == 0 && mix.isPreparing) {
        val cur = mix.preparationCurrent
        val tot = mix.preparationTotal
        return when {
            mix.isActivelyPreparing && cur != null && tot != null && tot > 0 ->
                "Preparing · $cur/$tot"
            mix.isQueued ->
                if (mix.targetTracks > 0) "Queued · 0/${mix.targetTracks}" else "Queued"
            mix.isActivelyPreparing ->
                if (mix.targetTracks > 0) "Preparing · 0/${mix.targetTracks}" else "Preparing"
            else -> "Waiting for picks"
        }
    }
    val trackWord = if (mix.trackCount == 1) "TRACK" else "TRACKS"
    val tracks = "${mix.trackCount} $trackWord"
    if (compact) return tracks
    return if (mix.kind.trim().lowercase(Locale.ROOT) == "seasonal") {
        val cc = mix.countryCode?.trim()?.takeIf { it.isNotEmpty() }?.uppercase(Locale.ROOT)
        val localPct = mix.localPct
        if (cc != null && localPct != null) {
            "$tracks · $localPct% $cc"
        } else {
            "$tracks · SEASONAL"
        }
    } else if (mix.ownedPct in 1..100) {
        "$tracks · ${mix.ownedPct}% LIBRARY"
    } else {
        tracks
    }
}

@Composable
fun DailyMixSleeveCard(
    mix: ContextualMixUi,
    onOpenDetail: () -> Unit,
    onPlayClick: () -> Unit,
    modifier: Modifier = Modifier,
    isActive: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val spec = remember(mix.slug) { mixSleeveSpecFor(mix.slug) }
    val tag = localizedMixSleeveTag(mix)
    val artistsSubtitle = remember(mix.tasteIsland, mix.subtitle) {
        mix.tasteIsland?.anchorArtists
            ?.takeIf { it.isNotEmpty() }
            ?.joinToString(", ")
            ?: mix.subtitle
    }
    val genresLine = remember(mix.tasteIsland) {
        mix.tasteIsland?.topTags
            ?.take(2)
            ?.joinToString(" · ")
            .orEmpty()
    }
    val trackCountLabel = pluralStringResource(
        org.soulbeet.app.R.plurals.android_plural_tracks,
        mix.trackCount,
        mix.trackCount,
    )
    val borderStroke = if (isActive) {
        BorderStroke(1.5.dp, spec.pillForeground.copy(alpha = 0.78f))
    } else {
        BorderStroke(1.dp, spec.borderColor)
    }

    Surface(
        onClick = onOpenDetail,
        shape = RoundedCornerShape(14.dp),
        color = colors.surface,
        border = borderStroke,
        modifier = modifier.width(216.dp),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            // Artwork top band
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(104.dp),
            ) {
                MixSleeveBackdrop(
                    slug = mix.slug,
                    layout = MixSleeveLayout.WIDE,
                    isActive = isActive,
                    modifier = Modifier.matchParentSize(),
                )
                Box(
                    modifier = Modifier
                        .matchParentSize()
                        .background(
                            Brush.verticalGradient(
                                colorStops = arrayOf(
                                    0.0f to Color(0x1F0B0414),
                                    0.55f to Color(0x470B0414),
                                    1.0f to Color(0xBD0B0414),
                                ),
                            ),
                        ),
                )
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(start = 12.dp, top = 6.dp, end = 6.dp, bottom = 12.dp),
                    verticalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        MixSleeveTagPill(
                            text = tag,
                            background = spec.pillBackground,
                            foreground = spec.pillForeground,
                            border = spec.borderColor,
                        )
                        Box(
                            modifier = Modifier
                                .size(48.dp)
                                .clip(CircleShape)
                                .clickable(role = Role.Button, onClick = onPlayClick),
                            contentAlignment = Alignment.Center,
                        ) {
                            Surface(
                                shape = CircleShape,
                                color = colors.leafSolid,
                                modifier = Modifier.size(36.dp),
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    Icon(
                                        imageVector = Icons.Filled.PlayArrow,
                                        contentDescription = stringResource(org.soulbeet.app.R.string.android_common_play_item_cd, mix.title),
                                        tint = colors.leafInk,
                                        modifier = Modifier.size(20.dp),
                                    )
                                }
                            }
                        }
                    }

                    Text(
                        text = mix.title,
                        style = type.titleMd.copy(fontWeight = FontWeight.Bold),
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            // Metadata lower band
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = artistsSubtitle,
                    style = type.bodySm.copy(lineHeight = 16.sp),
                    color = colors.textSecondary,
                    minLines = 2,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = genresLine.ifBlank { stringResource(org.soulbeet.app.R.string.android_mix_your_library) },
                        style = type.monoXs.copy(fontSize = 10.sp),
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Text(
                        text = trackCountLabel,
                        style = type.monoXs.copy(fontSize = 10.sp),
                        color = colors.textMuted,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
    }
}

internal enum class ViewBoxScaleMode {
    SLICE,
    MEET,
    STRETCH,
}

internal data class MotifViewBoxSpec(
    val width: Float,
    val height: Float,
    val scaleMode: ViewBoxScaleMode,
    val viewY: Float = 0f,
)

internal fun motifViewBoxSpecFor(motif: MixMotif): MotifViewBoxSpec = when (motif) {
    // Weather (4)
    MixMotif.RAINY_DAY -> MotifViewBoxSpec(400f, 200f, ViewBoxScaleMode.SLICE)
    MixMotif.SNOW_DAY,
    MixMotif.SUNNY_DAY,
    -> MotifViewBoxSpec(320f, 180f, ViewBoxScaleMode.SLICE)
    MixMotif.STORM_NIGHT -> MotifViewBoxSpec(320f, 180f, ViewBoxScaleMode.MEET)

    // Existing landscape moments (3)
    MixMotif.DRIVE -> MotifViewBoxSpec(400f, 220f, ViewBoxScaleMode.STRETCH)
    MixMotif.EVENING_UNWIND -> MotifViewBoxSpec(400f, 200f, ViewBoxScaleMode.SLICE)
    MixMotif.FRIDAY_NIGHT -> MotifViewBoxSpec(400f, 184f, ViewBoxScaleMode.SLICE)

    // Collection & Decades (5) + Rolling (3)
    MixMotif.FORGOTTEN_GEMS,
    MixMotif.DECADE_80S,
    MixMotif.DECADE_90S,
    MixMotif.DECADE_2000S,
    -> MotifViewBoxSpec(260f, 260f, ViewBoxScaleMode.MEET)

    MixMotif.FRESH_ARRIVALS,
    MixMotif.ROLLING_COMFORT,
    MixMotif.ROLLING_RADAR,
    MixMotif.ROLLING_DEEP_CUTS,
    -> MotifViewBoxSpec(260f, 212f, ViewBoxScaleMode.MEET, viewY = -18f)

    // Redesigned wide moments (5), seasonals (13), and fallback (1): 240x200 MEET so hero/wide never vertically crops
    MixMotif.MORNING,
    MixMotif.FOCUS,
    MixMotif.DINNER_GROOVE,
    MixMotif.LATE_NIGHT,
    MixMotif.SUNDAY_MORNING,
    MixMotif.SEASONAL_WINTER_HOLIDAY,
    MixMotif.SEASONAL_NEW_YEARS_EVE,
    MixMotif.SEASONAL_COZY_WINTER,
    MixMotif.SEASONAL_LUNAR_NEW_YEAR,
    MixMotif.SEASONAL_VALENTINES,
    MixMotif.SEASONAL_CARNIVAL,
    MixMotif.SEASONAL_CELTIC_SPRING,
    MixMotif.SEASONAL_SPRING,
    MixMotif.SEASONAL_SUMMER,
    MixMotif.SEASONAL_SUMMER_SOLSTICE,
    MixMotif.SEASONAL_LATE_SUMMER_RESET,
    MixMotif.SEASONAL_AUTUMN,
    MixMotif.SEASONAL_HALLOWEEN,
    MixMotif.FALLBACK,
    -> MotifViewBoxSpec(240f, 200f, ViewBoxScaleMode.MEET)
}

/**
 * Maps virtual SVG viewBox coordinates onto the Canvas using:
 * - [ViewBoxScaleMode.SLICE] (`xMaxYMid` or `xMidYMid` slice) for full-bleed landscape motifs
 * - [ViewBoxScaleMode.MEET] (`xMaxYMid` or `xMidYMid` meet) for 240x200 and 260x260 motifs so nothing clips vertically
 * - [ViewBoxScaleMode.STRETCH] for wireframe perspective grids
 */
internal class ViewBoxMapper(
    val canvasW: Float,
    val canvasH: Float,
    val viewW: Float,
    val viewH: Float,
    mode: ViewBoxScaleMode = ViewBoxScaleMode.SLICE,
    val viewX: Float = 0f,
    val viewY: Float = 0f,
    centerHorizontally: Boolean = false,
) {
    private val sx: Float = when (mode) {
        ViewBoxScaleMode.STRETCH -> canvasW / viewW
        ViewBoxScaleMode.MEET -> minOf(canvasW / viewW, canvasH / viewH)
        ViewBoxScaleMode.SLICE -> maxOf(canvasW / viewW, canvasH / viewH)
    }
    private val sy: Float = if (mode == ViewBoxScaleMode.STRETCH) canvasH / viewH else sx
    private val dx: Float = if (mode == ViewBoxScaleMode.STRETCH) {
        -viewX * sx
    } else {
        val drawnW = viewW * sx
        val anchorX = if (centerHorizontally) (canvasW - drawnW) * 0.5f else canvasW - drawnW
        anchorX - viewX * sx
    }
    private val dy: Float = if (mode == ViewBoxScaleMode.STRETCH) {
        -viewY * sy
    } else {
        val drawnH = viewH * sy
        val anchorY = (canvasH - drawnH) * 0.5f
        anchorY - viewY * sy
    }

    fun x(vx: Float): Float = dx + vx * sx
    fun y(vy: Float): Float = dy + vy * sy
    fun pt(vx: Float, vy: Float): Offset = Offset(x(vx), y(vy))
    fun s(v: Float): Float = v * sx
    fun sw(v: Float): Float = v * sx
    fun sh(v: Float): Float = v * sy
}
