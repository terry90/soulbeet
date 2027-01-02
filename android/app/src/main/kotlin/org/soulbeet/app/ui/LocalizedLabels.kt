package org.soulbeet.app.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.R
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.LivingMixFilterTab
import org.soulbeet.app.data.VibeFeelUi
import org.soulbeet.app.data.VibePresetUi
import org.soulbeet.app.data.VibeRotationUi
import org.soulbeet.app.data.WeatherConditionUi
import org.soulbeet.app.data.friendlyDiscoveryProfileLabel
import org.soulbeet.app.ui.components.normalizeMixSlug
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.ReplayGainMode
import java.util.Locale

internal fun MediaPlaybackUiState.previewHintResource(): Int {
    val play = activePlay
    return when {
        play?.isPreview != true || play.songId != currentTrackId ||
            play.expectedUserId.isBlank() || play.expectedServer.isBlank() -> R.string.android_player_preview_cd
        previewCanCount -> R.string.android_player_preview_can_count
        play.submitted -> R.string.android_player_preview_cd
        else -> R.string.android_player_preview_wont_count
    }
}

@Composable
internal fun DiscoverStudioMode.localizedLabel(): String = when (this) {
    DiscoverStudioMode.FOR_YOU -> stringResource(R.string.android_discover_mode_for_you)
    DiscoverStudioMode.PLAY_A_MOOD -> stringResource(R.string.android_discover_mode_play_mood)
    DiscoverStudioMode.LIVING_MIXES -> stringResource(R.string.android_discover_mode_living_mixes)
    DiscoverStudioMode.YOUR_SOUND -> stringResource(R.string.android_discover_mode_your_sound)
}

@Composable
internal fun LivingMixFilterTab.localizedLabel(): String = when (this) {
    LivingMixFilterTab.ALL -> stringResource(R.string.android_living_tab_all)
    LivingMixFilterTab.CUSTOM -> stringResource(R.string.android_living_tab_custom)
    LivingMixFilterTab.BUILTIN -> stringResource(R.string.android_living_tab_builtin)
}

@Composable
internal fun LibraryCategory.localizedLabel(): String = when (this) {
    LibraryCategory.PLAYLISTS -> stringResource(R.string.android_library_cat_playlists)
    LibraryCategory.TRACKS -> stringResource(R.string.android_library_cat_tracks)
    LibraryCategory.ALBUMS -> stringResource(R.string.android_library_cat_albums)
    LibraryCategory.ARTISTS -> stringResource(R.string.android_library_cat_artists)
    LibraryCategory.STARRED -> stringResource(R.string.android_library_cat_starred)
    LibraryCategory.DISCOVERY -> stringResource(R.string.library_tab_discovery)
    LibraryCategory.STATS -> stringResource(R.string.library_tab_stats)
    LibraryCategory.OFFLINE -> stringResource(R.string.android_library_cat_cached)
}

@Composable
internal fun SearchFilter.localizedLabel(): String = when (this) {
    SearchFilter.ALL -> stringResource(R.string.android_search_filter_all)
    SearchFilter.TRACKS -> stringResource(R.string.android_library_cat_tracks)
    SearchFilter.ALBUMS -> stringResource(R.string.android_library_cat_albums)
    SearchFilter.ARTISTS -> stringResource(R.string.android_library_cat_artists)
}

@Composable
internal fun FfiTrackSort.localizedLabel(): String = when (this) {
    FfiTrackSort.TITLE -> stringResource(R.string.android_library_sort_title)
    FfiTrackSort.ARTIST -> stringResource(R.string.android_library_sort_artist)
    FfiTrackSort.ALBUM -> stringResource(R.string.android_library_sort_album)
    FfiTrackSort.RECENTLY_ADDED -> stringResource(R.string.android_library_sort_recently_added)
    FfiTrackSort.PLAY_COUNT -> stringResource(R.string.android_library_sort_most_played)
    FfiTrackSort.RATING -> stringResource(R.string.android_library_sort_rating)
    FfiTrackSort.YEAR -> stringResource(R.string.android_library_sort_year)
    FfiTrackSort.DURATION -> stringResource(R.string.android_library_sort_duration)
}

@Composable
internal fun ReplayGainMode.localizedLabel(): String = when (this) {
    ReplayGainMode.OFF -> stringResource(R.string.android_settings_rg_off)
    ReplayGainMode.TRACK -> stringResource(R.string.android_settings_rg_track)
    ReplayGainMode.ALBUM -> stringResource(R.string.android_settings_rg_album)
    ReplayGainMode.AUTO -> stringResource(R.string.android_settings_rg_auto)
}

@Composable
internal fun ReplayGainMode.localizedDescription(): String = when (this) {
    ReplayGainMode.OFF -> stringResource(R.string.android_settings_rg_off_desc)
    ReplayGainMode.TRACK -> stringResource(R.string.android_settings_rg_track_desc)
    ReplayGainMode.ALBUM -> stringResource(R.string.android_settings_rg_album_desc)
    ReplayGainMode.AUTO -> stringResource(R.string.android_settings_rg_auto_desc)
}

@Composable
internal fun CultureSteeringOption.localizedShortLabel(country: String? = null): String = when (this) {
    CultureSteeringOption.MORE_LOCAL -> {
        val code = country?.trim()?.takeIf { it.isNotEmpty() }
        if (code != null) {
            stringResource(R.string.android_mix_steering_more_local, code)
        } else {
            stringResource(R.string.android_mix_steering_more_local_default)
        }
    }
    CultureSteeringOption.BALANCED -> stringResource(R.string.android_mix_steering_balanced)
    CultureSteeringOption.MORE_INTERNATIONAL -> stringResource(R.string.android_mix_steering_more_intl)
}

@Composable
internal fun VibeFeelUi.localizedLabel(): String = when (this) {
    VibeFeelUi.ACOUSTIC -> stringResource(R.string.vibe_feel_acoustic)
    VibeFeelUi.INSTRUMENTAL -> stringResource(R.string.vibe_feel_instrumental)
    VibeFeelUi.VOCALS -> stringResource(R.string.vibe_feel_vocals)
    VibeFeelUi.DANCEABLE -> stringResource(R.string.vibe_feel_danceable)
    VibeFeelUi.CHILL -> stringResource(R.string.vibe_feel_chill)
    VibeFeelUi.WARM -> stringResource(R.string.vibe_feel_warm)
    VibeFeelUi.UPBEAT -> stringResource(R.string.vibe_feel_upbeat)
    VibeFeelUi.MELANCHOLIC -> stringResource(R.string.vibe_feel_melancholic)
    VibeFeelUi.MOODY -> stringResource(R.string.vibe_feel_moody)
    VibeFeelUi.LATE_NIGHT -> stringResource(R.string.vibe_feel_late_night)
    VibeFeelUi.PARTY -> stringResource(R.string.vibe_feel_party)
    VibeFeelUi.INTIMATE -> stringResource(R.string.vibe_feel_intimate)
    VibeFeelUi.HIGH_ENERGY -> stringResource(R.string.vibe_feel_high_energy)
}

@Composable
internal fun VibeRotationUi.localizedLabel(): String = when (this) {
    VibeRotationUi.ALL_LIBRARY -> stringResource(R.string.vibe_rotation_everything)
    VibeRotationUi.FAVORITES_ONLY -> stringResource(R.string.vibe_rotation_favorites)
    VibeRotationUi.UNHEARD -> stringResource(R.string.vibe_rotation_unheard)
    VibeRotationUi.REDISCOVER -> stringResource(R.string.vibe_rotation_rediscover)
}

@StringRes
internal fun VibePresetUi.titleRes(): Int? = when (id) {
    "late_night_calm" -> R.string.vibe_preset_late_night_calm_title
    "upbeat_sunny" -> R.string.vibe_preset_upbeat_sunny_title
    "focus_instrumental" -> R.string.vibe_preset_focus_instrumental_title
    "deep_cuts" -> R.string.vibe_preset_deep_cuts_title
    else -> null
}

@Composable
internal fun VibePresetUi.localizedTitle(): String = titleRes()?.let { stringResource(it) } ?: title

@Composable
internal fun VibePresetUi.localizedSubtitle(): String = when (id) {
    "late_night_calm" -> stringResource(R.string.vibe_preset_late_night_calm_subtitle)
    "upbeat_sunny" -> stringResource(R.string.vibe_preset_upbeat_sunny_subtitle)
    "focus_instrumental" -> stringResource(R.string.vibe_preset_focus_instrumental_subtitle)
    "deep_cuts" -> stringResource(R.string.vibe_preset_deep_cuts_subtitle)
    else -> subtitle
}

@Composable
internal fun WeatherConditionUi.localizedLabel(): String = when (this) {
    WeatherConditionUi.RAINY -> stringResource(R.string.android_mood_weather_rainy)
    WeatherConditionUi.SNOWY -> stringResource(R.string.android_mood_weather_snowy)
    WeatherConditionUi.STORMY -> stringResource(R.string.android_mood_weather_stormy)
    WeatherConditionUi.SUNNY -> stringResource(R.string.android_mood_weather_sunny)
}

@Composable
internal fun localizedEnergyWord(percent: Int): String = when {
    percent <= 20 -> stringResource(R.string.vibe_energy_quiet)
    percent <= 42 -> stringResource(R.string.vibe_energy_mellow)
    percent <= 64 -> stringResource(R.string.vibe_energy_warm)
    percent <= 82 -> stringResource(R.string.vibe_energy_lively)
    else -> stringResource(R.string.vibe_energy_electric)
}

@Composable
internal fun localizedWeekdayShort(isoDay: Int): String = when (isoDay) {
    1 -> stringResource(R.string.android_mood_day_mon)
    2 -> stringResource(R.string.android_mood_day_tue)
    3 -> stringResource(R.string.android_mood_day_wed)
    4 -> stringResource(R.string.android_mood_day_thu)
    5 -> stringResource(R.string.android_mood_day_fri)
    6 -> stringResource(R.string.android_mood_day_sat)
    else -> stringResource(R.string.android_mood_day_sun)
}

@Composable
internal fun ContextualMixUi.localizedCompactPreparationPillLabel(): String? {
    val state = preparationState ?: return null
    return when (preparationPhase) {
        "Waiting" -> stringResource(R.string.android_common_queued)
        "PullingCandidates" -> stringResource(R.string.android_mix_prep_scanning)
        "GeneratingRecommendations" -> stringResource(R.string.android_mix_prep_curating)
        "SearchingSoulseek" -> stringResource(R.string.android_mix_prep_searching)
        "Downloading" -> stringResource(R.string.android_mix_prep_downloading)
        "Importing" -> stringResource(R.string.android_mix_prep_importing)
        else -> if (state.equals("preparing", ignoreCase = true)) {
            stringResource(R.string.android_mix_prep_preparing)
        } else {
            stringResource(R.string.android_mix_prep_pending)
        }
    }
}

@Composable
internal fun ContextualMixUi.localizedPreparationStatusLabel(): String? {
    val baseLabel = localizedCompactPreparationPillLabel() ?: return null
    val cur = preparationCurrent
    val tot = preparationTotal
    return if (isActivelyPreparing && cur != null && tot != null && tot > 0) {
        "$baseLabel $cur/$tot"
    } else {
        baseLabel
    }
}

@Composable
internal fun momentBadge(slug: String?): String {
    val key = normalizeMixSlug(slug.orEmpty())
    return stringResource(
        when {
            key.startsWith("taste_island_specialty_") -> R.string.mix_badge_specialty
            key.startsWith("taste_island_") -> R.string.mix_badge_daily_mix
            else -> R.string.android_mix_badge_moment
        },
    )
}

@Composable
internal fun localizedMixSleeveTag(mix: ContextualMixUi): String {
    if (mix.isSpecialtyTasteIsland) return stringResource(R.string.mix_badge_specialty)
    if (mix.isTasteIsland) return stringResource(R.string.mix_badge_daily_mix)
    val slug = normalizeMixSlug(mix.slug)
    return when {
        slug == "decade_80s" -> "1980S"
        slug == "decade_90s" -> "1990S"
        slug == "decade_2000s" -> "2000S"
        slug == "forgotten_gems" -> stringResource(R.string.android_mix_badge_vault)
        slug == "fresh_arrivals" -> stringResource(R.string.android_mix_badge_new)
        slug == "friday_night" -> stringResource(R.string.android_mix_badge_weekend)
        slug == "sunday_morning" -> stringResource(R.string.android_mix_badge_sunday)
        mix.offlinePriority -> stringResource(R.string.android_mix_badge_offline_priority)
        mix.kind.equals("seasonal", ignoreCase = true) -> stringResource(R.string.android_mix_badge_seasonal)
        mix.kind.equals("rolling", ignoreCase = true) -> stringResource(R.string.android_mix_badge_rolling)
        mix.kind.equals("moment", ignoreCase = true) -> stringResource(R.string.android_mix_badge_moment)
        else -> stringResource(R.string.android_mix_badge_mix)
    }
}

@Composable
internal fun localizedMixSleeveMeta(mix: ContextualMixUi, compact: Boolean): String {
    if (mix.trackCount == 0 && mix.isPreparing) {
        val cur = mix.preparationCurrent
        val tot = mix.preparationTotal
        val preparingLabel = stringResource(R.string.android_mix_prep_preparing)
        val queuedLabel = stringResource(R.string.android_common_queued)
        return when {
            mix.isActivelyPreparing && cur != null && tot != null && tot > 0 ->
                "$preparingLabel · $cur/$tot"
            mix.isQueued ->
                if (mix.targetTracks > 0) "$queuedLabel · 0/${mix.targetTracks}" else queuedLabel
            mix.isActivelyPreparing ->
                if (mix.targetTracks > 0) "$preparingLabel · 0/${mix.targetTracks}" else preparingLabel
            else -> stringResource(R.string.android_mix_awaiting_fill)
        }
    }
    val trackPart = pluralStringResource(R.plurals.android_plural_tracks_upper, mix.trackCount, mix.trackCount)
    if (compact) return trackPart
    val code = mix.countryCode?.trim()?.uppercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }
    val localPct = mix.localPct
    return when {
        mix.kind.trim().lowercase(Locale.ROOT) == "seasonal" -> {
            if (code != null && localPct != null) {
                "$trackPart · $localPct% $code"
            } else {
                "$trackPart · ${stringResource(R.string.android_mix_badge_seasonal)}"
            }
        }
        code != null && localPct != null -> "$trackPart · $localPct% $code"
        mix.ownedPct in 1..100 -> "$trackPart · ${stringResource(R.string.android_mix_meta_library_pct, mix.ownedPct.toString())}"
        else -> trackPart
    }
}

@Composable
internal fun localizedDiscoverUpdatedLabel(
    updatedAtMs: Long?,
    nowMs: Long = System.currentTimeMillis(),
    isRefreshing: Boolean = false,
    isOfflineOnly: Boolean = false,
): String {
    if (isRefreshing) return stringResource(R.string.android_discover_status_refreshing)
    if (isOfflineOnly) return stringResource(R.string.android_discover_status_offline_cache)
    val ts = updatedAtMs ?: return stringResource(R.string.android_discover_status_ready)
    val elapsedSecs = ((nowMs - ts) / 1_000L).coerceAtLeast(0L)
    return when {
        elapsedSecs < 60L -> stringResource(R.string.android_discover_updated_just_now)
        elapsedSecs < 3_600L -> stringResource(R.string.android_discover_updated_mins, (elapsedSecs / 60L).toInt())
        elapsedSecs < 86_400L -> stringResource(R.string.android_discover_updated_hours, (elapsedSecs / 3_600L).toInt())
        else -> stringResource(R.string.android_discover_updated_days, (elapsedSecs / 86_400L).toInt())
    }
}

@Composable
internal fun ContextualMixUi.localizedMixTitle(): String {
    if (!kind.equals("rolling", ignoreCase = true) || title != friendlyDiscoveryProfileLabel(slug)) {
        return title
    }
    return localizedDiscoveryProfileLabel(slug)
}

@Composable
internal fun localizedDiscoveryProfileLabel(rawProfile: String?, mixSlug: String? = null): String {
    val candidates = listOfNotNull(rawProfile, mixSlug)
    for (raw in candidates) {
        when (normalizeMixSlug(raw)) {
            "balanced", "weekly_radar", "fresh_picks" -> return stringResource(R.string.android_discover_profile_fresh_picks)
            "conservative", "comfort", "comfort_zone" -> return stringResource(R.string.android_discover_profile_comfort_zone)
            "adventurous", "deep_cuts" -> return stringResource(R.string.android_discover_profile_deep_cuts)
        }
    }
    return stringResource(R.string.android_discover_profile_fresh_picks)
}
