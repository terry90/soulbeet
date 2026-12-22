package org.soulbeet.app.data

import java.io.Serializable
import java.util.Locale

enum class AudioAnalysisTierUi(val wireValue: String) {
    FULL_AUDIO("full_audio"),
    BASIC_AUDIO("basic_audio"),
    LIBRARY_ONLY("library_only"),
    ;

    companion object {
        fun fromWire(raw: String?): AudioAnalysisTierUi = when (raw?.trim()?.lowercase(Locale.ROOT)) {
            "full_audio" -> FULL_AUDIO
            "basic_audio" -> BASIC_AUDIO
            else -> LIBRARY_ONLY
        }
    }
}

enum class VibeFeelUi(val wireValue: String, val label: String) {
    ACOUSTIC("acoustic", "Acoustic"),
    INSTRUMENTAL("instrumental", "Instrumental"),
    VOCALS("vocals", "Vocals"),
    DANCEABLE("danceable", "Danceable"),
    CHILL("chill", "Chill"),
    WARM("warm", "Warm"),
    UPBEAT("upbeat", "Upbeat"),
    MELANCHOLIC("melancholic", "Melancholic"),
    MOODY("moody", "Moody"),
    LATE_NIGHT("late_night", "Late Night"),
    PARTY("party", "Party"),
    INTIMATE("intimate", "Intimate"),
    HIGH_ENERGY("high_energy", "High Energy"),
    ;

    companion object {
        val PRIMARY: List<VibeFeelUi> = listOf(
            ACOUSTIC,
            INSTRUMENTAL,
            VOCALS,
            CHILL,
            WARM,
            UPBEAT,
            DANCEABLE,
            MOODY,
            LATE_NIGHT,
            INTIMATE,
        )

        fun fromWire(raw: String?): VibeFeelUi? {
            val normalized = raw?.trim()?.lowercase(Locale.ROOT) ?: return null
            return entries.firstOrNull { it.wireValue == normalized }
        }
    }
}

enum class VibeRotationUi(val wireValue: String, val label: String) {
    ALL_LIBRARY("all_library", "All Library"),
    FAVORITES_ONLY("favorites_only", "Favorites"),
    UNHEARD("unheard", "Unheard"),
    REDISCOVER("rediscover", "Rediscover"),
    ;

    companion object {
        fun fromWire(raw: String?): VibeRotationUi = when (raw?.trim()?.lowercase(Locale.ROOT)) {
            "favorites_only" -> FAVORITES_ONLY
            "unheard" -> UNHEARD
            "rediscover" -> REDISCOVER
            else -> ALL_LIBRARY
        }
    }
}

enum class WeatherConditionUi(val wireValue: String, val label: String) {
    RAINY("rainy", "Rainy"),
    SNOWY("snowy", "Snowy"),
    STORMY("stormy", "Stormy"),
    SUNNY("sunny", "Sunny"),
    ;

    companion object {
        fun fromWire(raw: String?): WeatherConditionUi? {
            val normalized = raw?.trim()?.lowercase(Locale.ROOT) ?: return null
            return entries.firstOrNull { it.wireValue == normalized }
        }
    }
}

data class HourWindowUi(
    val startHour: Int,
    val endHour: Int,
) : Serializable {
    fun formatLabel(): String = String.format(
        Locale.ROOT,
        "%02d:00 to %02d:00",
        startHour.coerceIn(0, 23),
        endHour.coerceIn(0, 23),
    )
}

data class CalendarWindowUi(
    val startMonth: Int,
    val startDay: Int,
    val endMonth: Int,
    val endDay: Int,
    val cleanupGraceDays: Int = 7,
)

data class VibeFilterUi(
    val energyMin: Int? = null,
    val energyMax: Int? = null,
    val bpmMin: Int? = null,
    val bpmMax: Int? = null,
    val feels: List<VibeFeelUi> = emptyList(),
    val styles: List<String> = emptyList(),
    val yearRange: Pair<Int, Int>? = null,
    val rotation: VibeRotationUi = VibeRotationUi.ALL_LIBRARY,
) {
    val isEmpty: Boolean
        get() = energyMin == null &&
            energyMax == null &&
            bpmMin == null &&
            bpmMax == null &&
            feels.isEmpty() &&
            styles.isEmpty() &&
            yearRange == null &&
            rotation == VibeRotationUi.ALL_LIBRARY

    fun summaryTags(): List<String> = buildList {
        describeEnergyBand(energyMin, energyMax)?.let(::add)
        when {
            bpmMin != null && bpmMax != null -> add("$bpmMin-$bpmMax BPM")
            bpmMin != null -> add("$bpmMin+ BPM")
            bpmMax != null -> add("Up to $bpmMax BPM")
        }
        feels.forEach { add(it.label) }
        styles.take(3).forEach { s ->
            val trimmed = s.trim()
            if (trimmed.isNotEmpty()) add(trimmed)
        }
        yearRange?.let { (start, end) ->
            when {
                start % 10 == 0 && end == start + 9 -> add("${start}s")
                start == end -> add(start.toString())
                else -> add("$start-$end")
            }
        }
        if (rotation != VibeRotationUi.ALL_LIBRARY) {
            add(rotation.label)
        }
    }

    fun suggestedTitle(): String {
        if (isEmpty) return "Library Mix"
        val parts = mutableListOf<String>()
        feels.firstOrNull()?.let { parts.add(it.label) }
            ?: describeEnergyShort(energyMin, energyMax)?.let { parts.add(it) }
        styles.firstOrNull()?.trim()?.takeIf { it.isNotEmpty() }?.let { parts.add(it) }
        yearRange?.let { (start, end) ->
            if (start % 10 == 0 && end == start + 9) {
                parts.add("${start}s")
            } else {
                parts.add("$start-$end")
            }
        }
        if (parts.isEmpty() && rotation != VibeRotationUi.ALL_LIBRARY) {
            parts.add(rotation.label)
        }
        if (parts.isEmpty()) {
            val firstTag = summaryTags().firstOrNull()
            return if (firstTag != null) "$firstTag Mix" else "Custom Mood Mix"
        }
        return "${parts.joinToString(" ")} Mix"
    }

    companion object {
        fun describeEnergyBand(min: Int?, max: Int?): String? = when {
            min == null && max == null -> null
            min == null && max != null && max <= 35 -> "Quiet & calm"
            min == null && max != null && max <= 55 -> "Mellow energy"
            min != null && max == null && min >= 70 -> "Electric energy"
            min != null && max == null && min >= 55 -> "Lively energy"
            min != null && max != null && max <= 45 -> "Calm energy ($min-$max%)"
            min != null && max != null && min >= 60 -> "High energy ($min-$max%)"
            min != null && max != null -> "Mid energy ($min-$max%)"
            min != null -> "Energy $min%+"
            max != null -> "Energy up to $max%"
            else -> null
        }

        fun describeEnergyShort(min: Int?, max: Int?): String? = when {
            min == null && max == null -> null
            max != null && max <= 45 -> "Calm"
            min != null && min >= 65 -> "High Energy"
            min != null && min >= 50 -> "Lively"
            else -> "Warm"
        }

        fun energyWord(percent: Int): String = when {
            percent <= 20 -> "Quiet"
            percent <= 42 -> "Mellow"
            percent <= 64 -> "Warm"
            percent <= 82 -> "Lively"
            else -> "Electric"
        }

        fun paceWord(bpm: Int): String = when {
            bpm < 85 -> "Slow"
            bpm < 105 -> "Steady"
            bpm < 124 -> "Mid-tempo"
            bpm < 142 -> "Driving"
            else -> "Fast"
        }
    }
}

data class VibePresetUi(
    val id: String,
    val title: String,
    val subtitle: String,
    val filter: VibeFilterUi,
)

data class StyleFacetUi(
    val label: String,
    val trackCount: Int,
)

data class DecadeFacetUi(
    val decade: Int,
    val label: String,
    val startYear: Int,
    val endYear: Int,
    val trackCount: Int,
)

data class VibeCapabilitiesUi(
    val tier: AudioAnalysisTierUi = AudioAnalysisTierUi.LIBRARY_ONLY,
    val analyzedTracks: Long = 0L,
    val fullProfileTracks: Long = 0L,
    val totalTracks: Long = 0L,
    val indexingActive: Boolean = false,
    val statusNote: String? = null,
    val availableStyles: List<StyleFacetUi> = emptyList(),
    val availableDecades: List<DecadeFacetUi> = emptyList(),
    val presets: List<VibePresetUi> = defaultVibePresets(),
)

fun defaultVibePresets(): List<VibePresetUi> = listOf(
    VibePresetUi(
        id = "late_night_calm",
        title = "Late Night Calm",
        subtitle = "Soft, unhurried tracks for quiet hours",
        filter = VibeFilterUi(
            energyMax = 45,
            bpmMax = 105,
            feels = listOf(VibeFeelUi.CHILL, VibeFeelUi.LATE_NIGHT),
        ),
    ),
    VibePresetUi(
        id = "upbeat_sunny",
        title = "Upbeat & Sunny",
        subtitle = "Bright grooves and feel-good momentum",
        filter = VibeFilterUi(
            energyMin = 55,
            bpmMin = 105,
            feels = listOf(VibeFeelUi.UPBEAT),
        ),
    ),
    VibePresetUi(
        id = "focus_instrumental",
        title = "Focus Instrumental",
        subtitle = "Steady instrumentals that stay out of your way",
        filter = VibeFilterUi(
            energyMax = 60,
            feels = listOf(VibeFeelUi.INSTRUMENTAL),
        ),
    ),
    VibePresetUi(
        id = "deep_cuts",
        title = "Deep Cuts",
        subtitle = "Beloved tracks you have not played in a while",
        filter = VibeFilterUi(
            rotation = VibeRotationUi.REDISCOVER,
        ),
    ),
)

data class VibePreviewResponseUi(
    val matchingCount: Int,
    val eligibleTotal: Int,
    val tier: AudioAnalysisTierUi,
    val summary: String,
    val summaryTags: List<String>,
    val generatedTitle: String,
    val tracks: List<ContextualMixTrackUi>,
)

data class SaveVibeMixRequestUi(
    val title: String,
    val subtitle: String? = null,
    val slug: String? = null,
    val filter: VibeFilterUi,
    val hourWindow: HourWindowUi? = null,
    val daysOfWeek: List<Int> = emptyList(),
    val weatherConditions: List<WeatherConditionUi> = emptyList(),
    val alwaysSurfaced: Boolean? = null,
    val targetTracks: Int? = null,
    val accent: String? = null,
)

data class MixSelectionRulesUi(
    val yearRange: Pair<Int, Int>? = null,
    val minRating: Int? = null,
    val minPlayCount: Int? = null,
    val maxPlayCount: Int? = null,
    val notPlayedDays: Int? = null,
    val addedWithinDays: Int? = null,
    val strictMatch: Boolean = false,
    val sortOrder: String = "rating_then_plays",
    val accent: String? = null,
    val vibe: VibeFilterUi? = null,
)

data class ContextualMixDefinitionUi(
    val slug: String,
    val ownerUserId: String? = null,
    val kind: String = "moment",
    val i18nKey: String = "",
    val customName: String? = null,
    val customDescription: String? = null,
    val builtIn: Boolean = false,
    val enabled: Boolean = true,
    val themeTags: List<String> = emptyList(),
    val internationalQueries: List<String> = emptyList(),
    val calendarWindow: CalendarWindowUi? = null,
    val hourWindow: HourWindowUi? = null,
    val daysOfWeek: List<Int> = emptyList(),
    val weatherConditions: List<WeatherConditionUi> = emptyList(),
    val alwaysSurfaced: Boolean = false,
    val countries: List<String> = emptyList(),
    val ownedRatio: Float = 1.0f,
    val defaultLocalRatio: Float? = null,
    val excludeFromCoreTaste: Boolean = false,
    val offlinePriority: Boolean = false,
    val targetTracks: Int = 25,
    val syncToNavidrome: Boolean = false,
    val selectionRules: MixSelectionRulesUi? = null,
) {
    val displayTitle: String
        get() = customName?.trim()?.takeIf { it.isNotEmpty() }
            ?: SoulbeetApiClient.defaultMixCopy(slug, i18nKey).first

    val displayDescription: String
        get() = customDescription?.trim()?.takeIf { it.isNotEmpty() }
            ?: SoulbeetApiClient.defaultMixCopy(slug, i18nKey).second

    val isPersonalCustom: Boolean
        get() = ownerUserId != null

    fun canEdit(isAdmin: Boolean): Boolean = ownerUserId != null || isAdmin

    fun canDelete(isAdmin: Boolean): Boolean = !builtIn && canEdit(isAdmin)

    fun scheduleSummary(): String {
        val parts = mutableListOf<String>()
        if (hourWindow != null) {
            parts.add(hourWindow.formatLabel())
        } else if (alwaysSurfaced || (daysOfWeek.isEmpty() && weatherConditions.isEmpty() && calendarWindow == null)) {
            parts.add("Any time")
        }
        if (daysOfWeek.isNotEmpty()) {
            parts.add(formatDaysSummary(daysOfWeek))
        }
        return parts.joinToString(" · ").ifBlank { "Any time" }
    }

    fun ruleSummaryPills(): List<String> = buildList {
        selectionRules?.vibe?.summaryTags()?.take(4)?.let(::addAll)
        if (isEmpty() && themeTags.isNotEmpty()) {
            themeTags.take(3).forEach { tag ->
                val clean = tag.trim().replaceFirstChar { it.titlecase(Locale.ROOT) }
                if (clean.isNotEmpty()) add(clean)
            }
        }
    }

    companion object {
        private val DAY_LABELS = mapOf(
            1 to "Mon",
            2 to "Tue",
            3 to "Wed",
            4 to "Thu",
            5 to "Fri",
            6 to "Sat",
            7 to "Sun",
        )

        fun formatDaysSummary(days: List<Int>): String {
            val sorted = days.filter { it in 1..7 }.distinct().sorted()
            return when {
                sorted.isEmpty() || sorted.size == 7 -> "Every day"
                sorted == listOf(1, 2, 3, 4, 5) -> "Weekdays"
                sorted == listOf(6, 7) -> "Weekends"
                else -> sorted.mapNotNull { DAY_LABELS[it] }.joinToString(", ")
            }
        }
    }
}

data class UpsertContextualMixRequestUi(
    val slug: String,
    val kind: String = "moment",
    val customName: String? = null,
    val customDescription: String? = null,
    val global: Boolean = false,
    val enabled: Boolean? = true,
    val themeTags: List<String> = emptyList(),
    val internationalQueries: List<String> = emptyList(),
    val calendarWindow: CalendarWindowUi? = null,
    val hourWindow: HourWindowUi? = null,
    val daysOfWeek: List<Int> = emptyList(),
    val weatherConditions: List<WeatherConditionUi> = emptyList(),
    val alwaysSurfaced: Boolean = true,
    val countries: List<String> = emptyList(),
    val ownedRatio: Float = 1.0f,
    val defaultLocalRatio: Float? = null,
    val excludeFromCoreTaste: Boolean = false,
    val offlinePriority: Boolean = false,
    val targetTracks: Int = 25,
    val syncToNavidrome: Boolean = false,
    val selectionRules: MixSelectionRulesUi? = null,
)

data class SimilarLibraryTrackUi(
    val songId: String,
    val title: String,
    val artist: String,
    val album: String? = null,
    val coverArtId: String? = null,
    val durationSecs: Long? = null,
    val rating: Int = 0,
    val starred: Boolean = false,
    val suffix: String? = null,
    val contentType: String? = null,
    val matchReason: String = "Similar feel",
)

data class TrackSoundProfileUi(
    val songId: String,
    val tier: AudioAnalysisTierUi = AudioAnalysisTierUi.LIBRARY_ONLY,
    val hasAudioProfile: Boolean = false,
    val energyLevel: Int? = null,
    val energyLabel: String? = null,
    val paceBpm: Int? = null,
    val paceLabel: String? = null,
    val musicalKey: String? = null,
    val characterTags: List<String> = emptyList(),
    val styles: List<String> = emptyList(),
    val similarTracks: List<SimilarLibraryTrackUi> = emptyList(),
)

data class ListeningStylePortraitUi(
    val explorationBalance: Int,
    val comfortPct: Int,
    val label: String,
    val editorialSummary: String,
)

data class RhythmStatUi(
    val label: String,
    val value: String,
    val detail: String? = null,
)

data class RisingArtistPortraitUi(
    val name: String,
    val recentPlays: Long,
    val totalPlays: Long,
    val badge: String,
    val coverArtId: String? = null,
)

data class FavoriteEraPortraitUi(
    val decade: Int,
    val label: String,
    val startYear: Int,
    val endYear: Int,
    val trackCount: Int,
    val sharePct: Int,
)

data class SignatureSoundPortraitUi(
    val label: String,
    val trackCount: Int,
    val sharePct: Int,
)

data class YourSoundPortraitUi(
    val tier: AudioAnalysisTierUi = AudioAnalysisTierUi.LIBRARY_ONLY,
    val totalTracks: Int = 0,
    val totalPlays: Long = 0L,
    val playedTracks: Int = 0,
    val favoritesCount: Int = 0,
    val exploredPct: Int = 0,
    val listeningStyle: ListeningStylePortraitUi,
    val rhythmStats: List<RhythmStatUi> = emptyList(),
    val risingArtists: List<RisingArtistPortraitUi> = emptyList(),
    val favoriteEras: List<FavoriteEraPortraitUi> = emptyList(),
    val signatureSounds: List<SignatureSoundPortraitUi> = emptyList(),
    val soundFeelSummary: String? = null,
)

/**
 * Ensures any track similarity label (including offline client-core reasons) stays in warm,
 * human music language with zero technical or internal jargon.
 */
internal fun sanitizeMatchReason(raw: String?): String {
    val trimmed = raw?.trim().orEmpty()
    if (trimmed.isEmpty()) return "Similar feel"
    val lower = trimmed.lowercase(Locale.ROOT)
    val hasTechnicalTerm = listOf(
        "sonic",
        "embedding",
        "centroid",
        "cosine",
        "quantile",
        "mmr",
        "mtg",
        "discogs-effnet",
        "effnet",
        "pipeline",
        "vector",
        "cluster",
    ).any { lower.contains(it) }
    if (!hasTechnicalTerm) return trimmed
    return when {
        lower.contains("close") || lower.contains("exact") -> "Close match"
        lower.contains("texture") || lower.contains("similar") -> "Similar feel"
        lower.contains("pace") || lower.contains("tempo") || lower.contains("bpm") -> "Shared mood & pace"
        else -> "Close match"
    }
}
