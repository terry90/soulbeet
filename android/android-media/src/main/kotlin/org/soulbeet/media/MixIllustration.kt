package org.soulbeet.media

import androidx.annotation.DrawableRes
import java.util.Locale

/** Keep daily numbers and specialty names intact across server and offline playlist keys. */
fun normalizeSleeveSlug(slug: String): String {
    val lowered = slug.trim().lowercase(Locale.ROOT)
    val stripped = when {
        lowered.startsWith("mix.taste_island.") -> lowered.removePrefix("mix.").replace('.', '_')
        lowered.startsWith("mix.seasonal.") -> lowered.removePrefix("mix.seasonal.")
        lowered.startsWith("mix.moment.") -> lowered.removePrefix("mix.moment.")
        lowered.startsWith("mix.rolling.") -> lowered.removePrefix("mix.rolling.")
        lowered.startsWith("mix.custom.") -> lowered.removePrefix("mix.custom.")
        else -> lowered
    }
    return stripped.replace('-', '_')
}

/** The phone, TV and car use the same resource and center crop. */
@DrawableRes
fun mixIllustration(slug: String): Int? {
    if (slug.trim().startsWith("mix.custom.", ignoreCase = true)) return null
    return when (normalizeSleeveSlug(slug)) {
        "late_night" -> R.drawable.sleeve_late_night
        "sunny_day" -> R.drawable.sleeve_sunny_day
        "focus", "deep_focus", "focus_flow" -> R.drawable.sleeve_focus
        "deep_cuts", "adventurous" -> R.drawable.sleeve_deep_cuts
        "drive", "drive_mix" -> R.drawable.sleeve_drive
        "rainy_day" -> R.drawable.sleeve_rainy_day
        "taste_island_core_1" -> R.drawable.sleeve_taste_island_core_1
        "taste_island_core_2" -> R.drawable.sleeve_taste_island_core_2
        "taste_island_core_3" -> R.drawable.sleeve_taste_island_core_3
        "taste_island_core_4" -> R.drawable.sleeve_taste_island_core_4
        "taste_island_core_5" -> R.drawable.sleeve_taste_island_core_5
        "taste_island_core_6" -> R.drawable.sleeve_taste_island_core_6
        else -> null
    }
}
