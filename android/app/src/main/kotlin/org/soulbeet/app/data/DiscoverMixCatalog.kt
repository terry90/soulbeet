package org.soulbeet.app.data

import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.normalizeMixSlug
import java.util.Locale

internal const val MIN_DECADE_TRACKS = 10

private val WEATHER_MOMENT_SLUGS = setOf(
    "rainy_day",
    "snow_day",
    "storm_night",
    "sunny_day",
)

private val DRIVE_MOMENT_SLUGS = setOf(
    "drive",
    "drive_mix",
)

private val VAULT_CORE_SLUGS = setOf(
    "forgotten_gems",
    "fresh_arrivals",
)

internal data class DiscoverFeedSections(
    val seasonalHero: ContextualMixUi?,
    val allActiveMoments: List<ContextualMixUi>,
    val topRightNowMoments: List<ContextualMixUi>,
    val coreDailyMixes: List<ContextualMixUi>,
    val specialtyDailyMixes: List<ContextualMixUi>,
    val rollingMixes: List<ContextualMixUi>,
    val forgottenGems: ContextualMixUi?,
    val freshArrivals: ContextualMixUi?,
    val qualifyingDecades: List<ContextualMixUi>,
) {
    val hasDailyMixes: Boolean
        get() = coreDailyMixes.isNotEmpty() || specialtyDailyMixes.isNotEmpty()

    val hasVaultContent: Boolean
        get() = forgottenGems != null || freshArrivals != null || qualifyingDecades.isNotEmpty()
}

internal fun isDecadeMixSlug(slug: String): Boolean =
    normalizeMixSlug(slug).startsWith("decade_")

internal fun isVaultBuiltInSlug(slug: String): Boolean {
    val normalized = normalizeMixSlug(slug)
    return normalized in VAULT_CORE_SLUGS || normalized.startsWith("decade_")
}

internal fun isWeatherMomentSlug(slug: String): Boolean =
    normalizeMixSlug(slug) in WEATHER_MOMENT_SLUGS

internal fun isDriveMomentSlug(slug: String): Boolean =
    normalizeMixSlug(slug) in DRIVE_MOMENT_SLUGS

internal fun decadeDisplayLabel(slug: String): String = when (normalizeMixSlug(slug)) {
    "decade_60s" -> "1960s"
    "decade_70s" -> "1970s"
    "decade_80s" -> "1980s"
    "decade_90s" -> "1990s"
    "decade_2000s" -> "2000s"
    "decade_2010s" -> "2010s"
    "decade_2020s" -> "2020s"
    else -> {
        val suffix = normalizeMixSlug(slug).removePrefix("decade_")
        if (suffix.length == 3 && suffix.endsWith("s")) "19$suffix" else suffix.uppercase(Locale.ROOT)
    }
}

internal fun decadeSortOrder(slug: String): Int = when (normalizeMixSlug(slug)) {
    "decade_60s" -> 1960
    "decade_70s" -> 1970
    "decade_80s" -> 1980
    "decade_90s" -> 1990
    "decade_2000s" -> 2000
    "decade_2010s" -> 2010
    "decade_2020s" -> 2020
    else -> 9999
}

internal fun rollingMixSortOrder(slug: String): Int = when (normalizeMixSlug(slug)) {
    "balanced", "weekly_radar" -> 0
    "conservative", "comfort" -> 1
    "adventurous", "deep_cuts" -> 2
    else -> 3
}

internal fun List<ContextualMixUi>.rollingMixFor(profile: String?, slug: String?): ContextualMixUi? =
    firstOrNull { mix ->
        mix.kind.equals("rolling", ignoreCase = true) &&
            (isActiveMixSlug(mix.slug, profile) || isActiveMixSlug(mix.slug, slug))
    }

internal fun friendlyDiscoveryProfileLabel(rawProfile: String?, mixSlug: String? = null): String {
    val candidates = listOfNotNull(rawProfile, mixSlug)
    for (raw in candidates) {
        val normalized = normalizeMixSlug(raw)
        when (normalized) {
            "balanced", "weekly_radar", "fresh_picks" -> return "Fresh Picks"
            "conservative", "comfort", "comfort_zone" -> return "Comfort Zone"
            "adventurous", "deep_cuts" -> return "Deep Cuts"
        }
    }
    return "Fresh Picks"
}

internal fun formatDiscoverUpdatedLabel(
    updatedAtMs: Long?,
    nowMs: Long = System.currentTimeMillis(),
    isRefreshing: Boolean = false,
    isOfflineOnly: Boolean = false,
): String {
    if (isRefreshing) return "Refreshing..."
    if (isOfflineOnly) return "Offline cache"
    val ts = updatedAtMs ?: return "Ready"
    val elapsedSecs = ((nowMs - ts) / 1_000L).coerceAtLeast(0L)
    return when {
        elapsedSecs < 60L -> "Updated just now"
        elapsedSecs < 3_600L -> "Updated ${elapsedSecs / 60L}m ago"
        elapsedSecs < 86_400L -> "Updated ${elapsedSecs / 3_600L}h ago"
        else -> "Updated ${elapsedSecs / 86_400L}d ago"
    }
}

/**
 * Selects up to [maxCount] Right Now moments prioritizing Drive Mix, active Weather moment,
 * and primary Time-of-Day / Weekday moment, filling any remaining slots from [allActiveMoments].
 */
internal fun selectTopRightNowMoments(
    allActiveMoments: List<ContextualMixUi>,
    maxCount: Int = 3,
): List<ContextualMixUi> {
    if (allActiveMoments.size <= maxCount) return allActiveMoments
    val selected = ArrayList<ContextualMixUi>(maxCount)
    val seenSlugs = HashSet<String>(maxCount)

    fun pickFirst(predicate: (ContextualMixUi) -> Boolean) {
        if (selected.size >= maxCount) return
        val match = allActiveMoments.firstOrNull { mix ->
            val key = normalizeMixSlug(mix.slug)
            key !in seenSlugs && predicate(mix)
        } ?: return
        seenSlugs.add(normalizeMixSlug(match.slug))
        selected.add(match)
    }

    pickFirst { isDriveMomentSlug(it.slug) }
    pickFirst { isWeatherMomentSlug(it.slug) }
    pickFirst { !isDriveMomentSlug(it.slug) && !isWeatherMomentSlug(it.slug) }

    for (mix in allActiveMoments) {
        if (selected.size >= maxCount) break
        val key = normalizeMixSlug(mix.slug)
        if (seenSlugs.add(key)) {
            selected.add(mix)
        }
    }
    return selected
}

/**
 * Partitions backend contextual mixes into the three uncluttered Discover sections:
 * 1. Right Now (seasonal spotlight + active moments, top 3 featured)
 * 2. Your Sound (core & specialty Daily Mixes + rolling discovery mixes)
 * 3. From Your Vault (Forgotten Gems, Fresh Arrivals, and >= 10-track Time Capsules)
 */
internal fun partitionDiscoverMixes(
    mixes: List<ContextualMixUi>,
    minDecadeTracks: Int = MIN_DECADE_TRACKS,
): DiscoverFeedSections {
    val seasonalHero = mixes.firstOrNull {
        it.kind.equals("seasonal", ignoreCase = true) && (it.trackCount > 0 || it.isPreparing)
    }

    val dailyMixes = mixes.filter { it.isTasteIsland }
    val (specialtyDailyMixes, rawCoreDailyMixes) = dailyMixes.partition { it.isSpecialtyTasteIsland }
    val coreDailyMixes = rawCoreDailyMixes.sortedBy {
        it.tasteIsland?.islandIndex?.takeIf { idx -> idx > 0 } ?: Int.MAX_VALUE
    }

    val allActiveMoments = mixes.filter { mix ->
        mix.kind.equals("moment", ignoreCase = true) &&
            !mix.isTasteIsland &&
            !isVaultBuiltInSlug(mix.slug)
    }
    val topRightNowMoments = selectTopRightNowMoments(allActiveMoments, maxCount = 3)

    val rollingMixes = mixes
        .filter { it.kind.equals("rolling", ignoreCase = true) }
        .sortedBy { rollingMixSortOrder(it.slug) }

    val forgottenGems = mixes.firstOrNull { normalizeMixSlug(it.slug) == "forgotten_gems" }
    val freshArrivals = mixes.firstOrNull { normalizeMixSlug(it.slug) == "fresh_arrivals" }
    val qualifyingDecades = mixes
        .filter { isDecadeMixSlug(it.slug) && it.trackCount >= minDecadeTracks }
        .sortedBy { decadeSortOrder(it.slug) }

    return DiscoverFeedSections(
        seasonalHero = seasonalHero,
        allActiveMoments = allActiveMoments,
        topRightNowMoments = topRightNowMoments,
        coreDailyMixes = coreDailyMixes,
        specialtyDailyMixes = specialtyDailyMixes,
        rollingMixes = rollingMixes,
        forgottenGems = forgottenGems,
        freshArrivals = freshArrivals,
        qualifyingDecades = qualifyingDecades,
    )
}
