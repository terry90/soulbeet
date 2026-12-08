package org.soulbeet.app

import java.util.Calendar
import java.util.Locale
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AcquireWsEvent
import org.soulbeet.app.data.CoarseLocationProvider
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.optNonNullString
import org.soulbeet.app.theme.BeetCanvas
import org.soulbeet.app.theme.BeetCanvasOled
import org.soulbeet.app.theme.soulbeetPaletteFor
import org.soulbeet.app.ui.components.MixMotif
import org.soulbeet.app.ui.components.MixShelfBucket
import org.soulbeet.app.ui.components.ViewBoxScaleMode
import org.soulbeet.app.ui.components.classifyMixShelf
import org.soulbeet.app.ui.components.extractCleanFallbackInitial
import org.soulbeet.app.ui.components.formatMixSleeveMeta
import org.soulbeet.app.ui.components.formatMixSleeveTag
import org.soulbeet.app.ui.components.mixSleeveSpecFor
import org.soulbeet.app.ui.components.motifViewBoxSpecFor
import org.soulbeet.app.ui.components.normalizeMixSlug
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.app.ui.components.seasonalHeroScrimSpec
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrackSort

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FormattingAndThemeTest {

    @Test
    fun formatDurationHandlesZeroMinutesAndHours() {
        assertEquals("00:00", FormattingUtils.formatDurationMs(-500L))
        assertEquals("03:42", FormattingUtils.formatDurationSecs(222L))
        assertEquals("1:05:12", FormattingUtils.formatDurationSecs(3912L))
    }

    @Test
    fun cacheBudgetFormattingAndFractions() {
        assertEquals("0 B", FormattingUtils.formatBytes(0L))
        assertEquals("512 KB", FormattingUtils.formatBytes(512L * 1024L))
        assertEquals("320 MB", FormattingUtils.formatBytes(320L * 1024L * 1024L))
        assertEquals(
            "1.5 GB / 4.0 GB",
            FormattingUtils.formatCacheBudget(
                usedBytes = (1.5 * 1024 * 1024 * 1024).toLong(),
                maxBytes = 4L * 1024L * 1024L * 1024L,
            ),
        )
        assertEquals(0.25f, FormattingUtils.cacheBudgetFraction(250L, 1_000L), 0.001f)
        assertEquals(1.0f, FormattingUtils.cacheBudgetFraction(2_000L, 1_000L), 0.001f)
        assertEquals(0.0f, FormattingUtils.cacheBudgetFraction(500L, 0L), 0.001f)
    }

    @Test
    fun tasteDnaSummaryNormalizesAndFormatsTopLocales() {
        val summary = FormattingUtils.formatTasteDnaSummary(
            listOf("fr" to 0.38f, "us" to 0.50f, "jp" to 0.12f),
        )
        assertEquals("US 50% · FR 38% · JP 12%", summary)
        assertEquals("No locale signal yet", FormattingUtils.formatTasteDnaSummary(emptyList()))
    }

    @Test
    fun codecBadgeReflectsQualityProfile() {
        assertEquals(
            "OPUS 160",
            FormattingUtils.formatCodecBadge("flac", 980L, FfiAudioQualityProfile.CellularOpus160),
        )
        assertEquals(
            "FLAC",
            FormattingUtils.formatCodecBadge("flac", 980L, FfiAudioQualityProfile.LosslessFlac),
        )
        assertEquals(
            "MP3 320",
            FormattingUtils.formatCodecBadge("mp3", 320L, FfiAudioQualityProfile.LosslessFlac),
        )
    }

    @Test
    fun discoveryReasonAndExpiryParsing() {
        assertEquals(
            "Because you starred Daft Punk",
            FormattingUtils.parseDiscoveryReason("""{"summary":"Because you starred Daft Punk"}"""),
        )
        assertEquals(
            "FRENCH ELECTRO",
            FormattingUtils.parseDiscoveryReason("""{"signal":"french_electro"}"""),
        )
        assertNull(FormattingUtils.parseDiscoveryReason("  "))

        val now = 1_700_000_000_000L
        val nineDaysLaterIso = java.time.Instant.ofEpochMilli(now + 9L * 86_400_000L + 3_600_000L).toString()
        assertEquals("9D LEFT", FormattingUtils.formatExpiryCountdown(nineDaysLaterIso, nowEpochMs = now))
    }

    @Test
    fun oledThemeSwitchTogglesCanvasToTrueBlack() {
        val midnight = soulbeetPaletteFor(oledMode = false)
        val oled = soulbeetPaletteFor(oledMode = true)

        assertFalse(midnight.isOled)
        assertEquals(BeetCanvas, midnight.canvas)

        assertTrue(oled.isOled)
        assertEquals(BeetCanvasOled, oled.canvas)
    }

    @Test
    fun apiClientExtractsAuthTokenCookieParsesTokenPrefixesAndNormalizesUrls() {
        val cookies = listOf(
            "other=abc; Path=/",
            "auth_token=tok_secret_123; HttpOnly; SameSite=Lax; Path=/",
        )
        assertEquals("tok_secret_123", SoulbeetApiClient.extractAuthTokenFromCookies(cookies))
        assertNull(SoulbeetApiClient.extractAuthTokenFromCookies(listOf("session=xyz")))

        val parsedBearer = SoulbeetApiClient.parseTokenInput("Bearer my_jwt_99", defaultIsBearer = false)
        assertEquals(StoredAuthKind.BEARER, parsedBearer.authKind)
        assertEquals("my_jwt_99", parsedBearer.token)

        val parsedCookie = SoulbeetApiClient.parseTokenInput("auth_token=cook_77; Path=/", defaultIsBearer = true)
        assertEquals(StoredAuthKind.COOKIE, parsedCookie.authKind)
        assertEquals("cook_77", parsedCookie.token)

        val rawBearer = SoulbeetApiClient.parseTokenInput("raw_tok", defaultIsBearer = true)
        assertEquals(StoredAuthKind.BEARER, rawBearer.authKind)
        assertEquals("raw_tok", rawBearer.token)

        assertEquals("https://music.example.com", SoulbeetApiClient.normalizeBaseUrl("music.example.com/"))
        assertEquals("http://192.168.1.5:9765", SoulbeetApiClient.normalizeBaseUrl("http://192.168.1.5:9765/"))
    }

    @Test
    fun acquireAndPlayWsFrameParserHandlesAllStagesAndFiltersRequestId() {
        val reqId = "req-abc"

        // Non-matching request_id is ignored
        assertNull(
            SoulbeetApiClient.parseAcquireAndPlayWsFrame(
                """{"AcquireAndPlay":{"request_id":"other","stage":{"stage":"importing"}}}""",
                reqId,
            ),
        )

        // Progress stages
        assertEquals(
            AcquireWsEvent.Progress("ACQUIRING…"),
            SoulbeetApiClient.parseAcquireAndPlayWsFrame(
                """{"AcquireAndPlay":{"request_id":"req-abc","stage":{"stage":"acquiring","backend_id":"slskd"}}}""",
                reqId,
            ),
        )
        assertEquals(
            AcquireWsEvent.Progress("IMPORTING…"),
            SoulbeetApiClient.parseAcquireAndPlayWsFrame(
                """{"AcquireAndPlay":{"request_id":"req-abc","stage":{"stage":"importing"}}}""",
                reqId,
            ),
        )
        assertEquals(
            AcquireWsEvent.Progress("INDEXING…"),
            SoulbeetApiClient.parseAcquireAndPlayWsFrame(
                """{"AcquireAndPlay":{"request_id":"req-abc","stage":{"stage":"indexing"}}}""",
                reqId,
            ),
        )

        // Ready
        assertEquals(
            AcquireWsEvent.Ready(songId = "song-999", codec = "opus"),
            SoulbeetApiClient.parseAcquireAndPlayWsFrame(
                """{"AcquireAndPlay":{"request_id":"req-abc","stage":{"stage":"ready","navidrome_song_id":"song-999","codec":"opus"}}}""",
                reqId,
            ),
        )

        // NeedsManualChoice
        assertEquals(
            AcquireWsEvent.NeedsManualChoice(searchId = "srch-1"),
            SoulbeetApiClient.parseAcquireAndPlayWsFrame(
                """{"AcquireAndPlay":{"request_id":"req-abc","stage":{"stage":"needs_manual_choice","search_id":"srch-1"}}}""",
                reqId,
            ),
        )

        // Failed
        assertEquals(
            AcquireWsEvent.Failed("No peer available"),
            SoulbeetApiClient.parseAcquireAndPlayWsFrame(
                """{"AcquireAndPlay":{"request_id":"req-abc","stage":{"stage":"failed","failure":{"message":"No peer available"}}}}""",
                reqId,
            ),
        )
    }

    @Test
    fun optNonNullStringReturnsNullForJsonNullAndBlanks() {
        val obj = JSONObject("""{"present":"hello","nil":null,"blank":"   "}""")
        assertEquals("hello", obj.optNonNullString("present"))
        assertNull(obj.optNonNullString("nil"))
        assertNull(obj.optNonNullString("blank"))
        assertNull(obj.optNonNullString("missing"))
    }

    @Test
    fun parseLyricsResponseSkipsEmptySyncedEntryAndParsesMultiLineLrc() {
        val raw = """
            [
                {
                    "display_artist": "Daft Punk",
                    "display_title": "Instant Crush",
                    "lang": "en",
                    "synced": true,
                    "offset_ms": 0,
                    "lines": []
                },
                {
                    "display_artist": "Daft Punk",
                    "display_title": "Instant Crush",
                    "lang": "en",
                    "synced": false,
                    "offset_ms": 0,
                    "lines": [
                        {"start_ms": null, "text": "[00:12.50]First line"},
                        {"start_ms": null, "text": "[00:18.00]Second line"}
                    ]
                }
            ]
        """.trimIndent()

        val parsed = SoulbeetApiClient.parseLyricsResponse(raw)
        assertTrue(parsed != null)
        assertTrue(parsed!!.synced)
        assertEquals(2, parsed.lines.size)
        assertEquals(12_500L, parsed.lines[0].startMs)
        assertEquals("First line", parsed.lines[0].text)
        assertEquals(18_000L, parsed.lines[1].startMs)
        assertEquals("Second line", parsed.lines[1].text)
    }

    @Test
    fun libraryCategoryIncludesTracksAfterPlaylistsAndSortDefaultsAreSensible() {
        val entries = LibraryCategory.entries
        assertEquals(LibraryCategory.PLAYLISTS, entries[0])
        assertEquals(LibraryCategory.TRACKS, entries[1])
        assertEquals("Tracks", LibraryCategory.TRACKS.label)
        assertTrue(entries.indexOf(LibraryCategory.TRACKS) < entries.indexOf(LibraryCategory.ARTISTS))
        assertTrue(entries.indexOf(LibraryCategory.TRACKS) < entries.indexOf(LibraryCategory.ALBUMS))

        assertTrue(defaultAscendingForTrackSort(FfiTrackSort.TITLE))
        assertTrue(defaultAscendingForTrackSort(FfiTrackSort.ARTIST))
        assertTrue(defaultAscendingForTrackSort(FfiTrackSort.ALBUM))
        assertFalse(defaultAscendingForTrackSort(FfiTrackSort.RECENTLY_ADDED))
        assertFalse(defaultAscendingForTrackSort(FfiTrackSort.PLAY_COUNT))
        assertFalse(defaultAscendingForTrackSort(FfiTrackSort.RATING))
        assertFalse(defaultAscendingForTrackSort(FfiTrackSort.YEAR))
        assertFalse(defaultAscendingForTrackSort(FfiTrackSort.DURATION))

        assertEquals("Title", trackSortLabel(FfiTrackSort.TITLE))
        assertEquals("Most Played", trackSortLabel(FfiTrackSort.PLAY_COUNT))
        assertEquals("Recently Added", trackSortLabel(FfiTrackSort.RECENTLY_ADDED))
    }

    @Test
    fun libraryCategoryOfflineLabelIsCachedAndPlaylistsPartitionCleanly() {
        assertEquals("Cached", LibraryCategory.OFFLINE.label)

        val userPl = org.soulbeet.core.FfiPlaylist(
            id = "pl-user",
            name = "Gym",
            comment = null,
            owner = "alice",
            songCount = 12L,
            durationSecs = 2400L,
            coverArtId = null,
            isSmart = false,
            kind = "user",
            slug = null,
            changedAt = null,
            updatedAt = 0L,
        )
        val seasonalPl = userPl.copy(
            id = "pl-seasonal",
            name = "Winter Holiday",
            isSmart = true,
            kind = "seasonal",
            slug = "winter_holiday",
        )
        val discoveryPl = userPl.copy(
            id = "pl-disc",
            name = "Balanced",
            isSmart = true,
            kind = "discovery",
            slug = null,
        )
        val ctxMix = org.soulbeet.app.data.ContextualMixUi(
            slug = "winter_holiday",
            kind = "seasonal",
            i18nKey = "mix.seasonal.winter_holiday",
            title = "Winter Holiday",
            subtitle = "Seasonal",
            countryCode = "FR",
            localPct = 50,
            ownedPct = 75,
            offlinePriority = false,
            excludeFromCoreTaste = true,
            steering = org.soulbeet.app.data.CultureSteeringOption.BALANCED,
            activeFrom = null,
            activeUntil = null,
            expiresAt = null,
            navidromePlaylistId = "pl-seasonal",
            trackCount = 9,
            targetTracks = 25,
        )
        val state = AppUiState(
            playlists = listOf(userPl, seasonalPl, discoveryPl),
            contextualMixes = listOf(ctxMix),
        )
        assertEquals(listOf("pl-user"), state.userPlaylists.map { it.id })
        assertEquals(listOf("pl-disc"), state.soulbeetMixPlaylists.map { it.id })
        assertEquals(listOf("pl-disc"), state.homeFallbackMixPlaylists.map { it.id })

        // Home renders seasonalHeroMix AND rollingAndMomentMixes split shelves, so homeFallbackMixPlaylists
        // must exclude mixes already shown in either the hero or the split shelves (by playlist ID or slug,
        // including hyphenated slugs from sync.rs slugify() and mix.custom. prefixes).
        val momentPl = userPl.copy(id = "pl-moment", name = "Drive", isSmart = true, kind = "moment", slug = "drive")
        val slugMatchedPl = userPl.copy(id = "pl-evening-local", name = "Evening Unwind", isSmart = true, kind = "moment", slug = "mix.moment.evening_unwind")
        val hyphenatedPl = userPl.copy(id = "pl-late-night", name = "Late Night", isSmart = true, kind = "moment", slug = "late-night")
        val customPl = userPl.copy(id = "pl-custom-vibe", name = "My Vibe", isSmart = true, kind = "moment", slug = "mix.custom.my-vibe")
        val momentMix = ctxMix.copy(slug = "drive", kind = "moment", navidromePlaylistId = "pl-moment")
        val eveningMixNoPlId = ctxMix.copy(slug = "evening_unwind", kind = "moment", navidromePlaylistId = null)
        val lateNightNoPlId = ctxMix.copy(slug = "late_night", kind = "moment", navidromePlaylistId = null)
        val customMixNoPlId = ctxMix.copy(slug = "my_vibe", kind = "moment", navidromePlaylistId = null)
        val stateWithMoment = AppUiState(
            playlists = listOf(seasonalPl, momentPl, slugMatchedPl, hyphenatedPl, customPl, discoveryPl),
            contextualMixes = listOf(ctxMix, momentMix, eveningMixNoPlId, lateNightNoPlId, customMixNoPlId),
        )
        assertEquals(
            listOf("drive", "evening_unwind", "late_night", "my_vibe"),
            stateWithMoment.rollingAndMomentMixes.map { it.slug },
        )
        assertEquals(listOf("pl-disc"), stateWithMoment.homeFallbackMixPlaylists.map { it.id })

        // Offline fallback: when contextualMixes is empty, homeFallbackMixPlaylists still surfaces non-empty mixes.
        val offlineState = AppUiState(
            playlists = listOf(seasonalPl, momentPl, discoveryPl),
            contextualMixes = emptyList(),
        )
        assertEquals(listOf("pl-seasonal", "pl-moment", "pl-disc"), offlineState.homeFallbackMixPlaylists.map { it.id })
    }

    @Test
    fun parseLyricsResponsePreservesInstrumentalBreaksAndLeavesSectionHeadersUntouched() {
        val syncedInstrumental = """
            [
                {
                    "synced": true,
                    "lines": [
                        {"start_ms": 1000, "text": "Intro"},
                        {"start_ms": 5000, "text": ""},
                        {"start_ms": 9000, "text": "Verse"}
                    ]
                }
            ]
        """.trimIndent()
        val parsedSynced = SoulbeetApiClient.parseLyricsResponse(syncedInstrumental)!!
        assertEquals(3, parsedSynced.lines.size)
        assertEquals(5000L, parsedSynced.lines[1].startMs)
        assertEquals("", parsedSynced.lines[1].text)

        val plainWithBrackets = """
            [
                {
                    "synced": false,
                    "lines": [
                        {"start_ms": null, "text": "[Chorus: Solo]"},
                        {"start_ms": null, "text": "Sing along now"}
                    ]
                }
            ]
        """.trimIndent()
        val parsedPlain = SoulbeetApiClient.parseLyricsResponse(plainWithBrackets)!!
        assertFalse(parsedPlain.synced)
        assertEquals(2, parsedPlain.lines.size)
        assertEquals("[Chorus: Solo]", parsedPlain.lines[0].text)
        assertEquals("Sing along now", parsedPlain.lines[1].text)
    }

    @Test
    fun defaultMixCopyUsesNeutralCanonicalTitlesAcrossAllBuiltins() {
        val cases = listOf(
            Triple("winter_holiday", "mix.seasonal.winter_holiday", "Christmas Mix"),
            Triple("new_years_eve", "mix.seasonal.new_years_eve", "New Year's Eve"),
            Triple("cozy_winter", "mix.seasonal.cozy_winter", "Cozy Winter"),
            Triple("lunar_new_year", "mix.seasonal.lunar_new_year", "Lunar New Year"),
            Triple("valentines", "mix.seasonal.valentines", "Date Night"),
            Triple("carnival", "mix.seasonal.carnival", "Carnival Beats"),
            Triple("celtic_spring", "mix.seasonal.celtic_spring", "Celtic Folk"),
            Triple("spring", "mix.seasonal.spring", "Spring Awakening"),
            Triple("summer", "mix.seasonal.summer", "Summer Anthems"),
            Triple("summer_solstice", "mix.seasonal.summer_solstice", "Midsummer Solstice"),
            Triple("late_summer_reset", "mix.seasonal.late_summer_reset", "Late Summer Reset"),
            Triple("autumn", "mix.seasonal.autumn", "Autumn Sessions"),
            Triple("halloween", "mix.seasonal.halloween", "Darkwave Halloween"),
            Triple("drive", "mix.moment.drive", "Drive Mix"),
            Triple("morning", "mix.moment.morning", "Morning Lift"),
            Triple("focus", "mix.moment.focus", "Deep Focus"),
            Triple("evening_unwind", "mix.moment.evening_unwind", "Evening Unwind"),
            Triple("dinner_groove", "mix.moment.dinner_groove", "Dinner Groove"),
            Triple("late_night", "mix.moment.late_night", "Late Night"),
            Triple("rainy_day", "mix.moment.rainy_day", "Rainy Day"),
            Triple("snow_day", "mix.moment.snow_day", "Snow Day"),
            Triple("storm_night", "mix.moment.storm_night", "Storm & Thunder"),
            Triple("sunny_day", "mix.moment.sunny_day", "Sunny Vibes"),
            Triple("friday_night", "mix.moment.friday_night", "Weekend Warmup"),
            Triple("sunday_morning", "mix.moment.sunday_morning", "Sunday Morning Coffee"),
            Triple("forgotten_gems", "mix.moment.forgotten_gems", "Forgotten Gems"),
            Triple("fresh_arrivals", "mix.moment.fresh_arrivals", "Fresh Arrivals"),
            Triple("decade_80s", "mix.moment.decade_80s", "80s Wave"),
            Triple("decade_90s", "mix.moment.decade_90s", "90s Mix"),
            Triple("decade_2000s", "mix.moment.decade_2000s", "2000s Mix"),
            Triple("conservative", "mix.rolling.conservative", "Comfort Zone"),
            Triple("comfort", "mix.rolling.comfort", "Comfort Zone"),
            Triple("balanced", "mix.rolling.balanced", "Fresh Picks"),
            Triple("weekly_radar", "mix.rolling.weekly_radar", "Fresh Picks"),
            Triple("adventurous", "mix.rolling.adventurous", "Deep Cuts"),
            Triple("deep_cuts", "mix.rolling.deep_cuts", "Deep Cuts"),
            Triple("late_coding", "mix.custom.late_coding", "Late Coding"),
            Triple("WINTER_HOLIDAY", "MIX.SEASONAL.WINTER_HOLIDAY", "Christmas Mix"),
            Triple("foo_bar", "custom_vibes", "Custom Vibes"),
            Triple("  late_coding  ", "", "Late Coding"),
            Triple("___", "...", "Curated Mix"),
        )
        for ((slug, key, expected) in cases) {
            val (title, subtitle) = SoulbeetApiClient.defaultMixCopy(slug, key)
            assertEquals("slug=$slug key=$key", expected, title)
            assertTrue("slug=$slug subtitle should be non-blank", subtitle.isNotBlank())
        }

        // Removed diwali mix falls back to humanized title and generic subtitle.
        val (diwaliTitle, diwaliSub) = SoulbeetApiClient.defaultMixCopy("diwali", "mix.seasonal.diwali")
        assertEquals("Diwali", diwaliTitle)
        assertEquals("Contextual Soulbeet mix", diwaliSub)

        // Weather-reactive mix subtitles match Rust UI i18n copy verbatim.
        assertEquals(
            "Soft acoustic folk, piano, and warm reflective melodies for rainy weather.",
            SoulbeetApiClient.defaultMixCopy("rainy_day", "mix.moment.rainy_day").second,
        )
        assertEquals(
            "Hushed Nordic folk, gentle piano, and ambient warmth for snowy skies.",
            SoulbeetApiClient.defaultMixCopy("snow_day", "mix.moment.snow_day").second,
        )
        assertEquals(
            "Brooding post-rock, shoegaze, and moody trip hop built for stormy weather.",
            SoulbeetApiClient.defaultMixCopy("storm_night", "mix.moment.storm_night").second,
        )
        assertEquals(
            "Bright funk, soul, indie pop, and sun-drenched grooves for clear skies.",
            SoulbeetApiClient.defaultMixCopy("sunny_day", "mix.moment.sunny_day").second,
        )
    }

    @Test
    fun weatherMixParsesCleanlyWhenWeatherPayloadIsPresent() {
        val client = SoulbeetApiClient()
        val parsed = client.parseContextualMix(
            JSONObject(
                """
                {
                    "slug": "snow_day",
                    "kind": "moment",
                    "i18n_key": "mix.moment.snow_day",
                    "owned_pct": 75,
                    "exclude_from_core_taste": false,
                    "track_count": 20,
                    "target_tracks": 25,
                    "weather_badge": {
                        "condition": "snowy",
                        "temperature_c": -2.1,
                        "weather_code": 75,
                        "is_day": true,
                        "location_label": "Oslo, NO"
                    }
                }
                """.trimIndent(),
            ),
        )
        assertEquals("Snow Day", parsed.title)
        assertEquals("moment", parsed.kind)
        assertEquals(20, parsed.trackCount)
    }

    @Test
    fun calendarDayOfWeekMapsToIsoWeekdayOneThroughSeven() {
        assertEquals(1, SoulbeetApiClient.calendarDayOfWeekToIso(Calendar.MONDAY))
        assertEquals(2, SoulbeetApiClient.calendarDayOfWeekToIso(Calendar.TUESDAY))
        assertEquals(3, SoulbeetApiClient.calendarDayOfWeekToIso(Calendar.WEDNESDAY))
        assertEquals(4, SoulbeetApiClient.calendarDayOfWeekToIso(Calendar.THURSDAY))
        assertEquals(5, SoulbeetApiClient.calendarDayOfWeekToIso(Calendar.FRIDAY))
        assertEquals(6, SoulbeetApiClient.calendarDayOfWeekToIso(Calendar.SATURDAY))
        assertEquals(7, SoulbeetApiClient.calendarDayOfWeekToIso(Calendar.SUNDAY))
    }

    @Test
    fun coarseLocationRoundingAndSanitizationHandleEdgeCases() {
        assertEquals(45.8, CoarseLocationProvider.roundToTenthDegree(45.764), 0.0)
        assertEquals(45.7, CoarseLocationProvider.roundToTenthDegree(45.74), 0.0)
        assertEquals(-33.9, CoarseLocationProvider.roundToTenthDegree(-33.8688), 0.0)
        assertEquals(0.0, CoarseLocationProvider.roundToTenthDegree(0.0), 0.0)

        // Ensure -0.0 and tiny negative values normalize to positive +0.0 (never "-0.0").
        val negZero = CoarseLocationProvider.roundToTenthDegree(-0.0)
        assertEquals(0L, java.lang.Double.doubleToRawLongBits(negZero))
        val tinyNeg = CoarseLocationProvider.roundToTenthDegree(-0.04)
        assertEquals(0L, java.lang.Double.doubleToRawLongBits(tinyNeg))

        // Valid coordinates are rounded to 0.1 degree.
        assertEquals(45.8 to 4.8, CoarseLocationProvider.sanitizeCoarseCoordinates(45.764, 4.8357))
        assertEquals(-33.9 to 151.2, CoarseLocationProvider.sanitizeCoarseCoordinates(-33.8688, 151.2093))
        assertEquals(0.0 to 0.1, CoarseLocationProvider.sanitizeCoarseCoordinates(-0.02, 0.09))

        // Invalid, out-of-range, and exact (0.0, 0.0) null-island fixes are rejected.
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(0.0, 0.0))
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(Double.NaN, 4.8))
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(45.8, Double.NaN))
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(Double.POSITIVE_INFINITY, 4.8))
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(45.8, Double.NEGATIVE_INFINITY))
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(90.1, 4.8))
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(-90.1, 4.8))
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(45.8, 180.1))
        assertNull(CoarseLocationProvider.sanitizeCoarseCoordinates(45.8, -180.1))
    }

    @Test
    fun contextualMixesUrlFormatsCoarseCoordsWithRootLocaleAndOmitsInvalidOnes() {
        val originalLocale = Locale.getDefault()
        try {
            // French locale uses comma as decimal separator; URL query params must still use dots.
            Locale.setDefault(Locale.FRANCE)

            val withCoords = SoulbeetApiClient.buildContextualMixesUrl(
                serverUrl = "https://music.example.com/",
                localHour = 14,
                localWeekday = 5,
                lat = 45.764,
                lon = -0.04,
            )
            assertEquals("14", withCoords.queryParameter("local_hour"))
            assertEquals("5", withCoords.queryParameter("local_weekday"))
            assertEquals("45.8", withCoords.queryParameter("lat"))
            assertEquals("0.0", withCoords.queryParameter("lon"))

            val negativeCoords = SoulbeetApiClient.buildContextualMixesUrl(
                serverUrl = "https://music.example.com",
                localHour = 8,
                localWeekday = 1,
                lat = -33.8688,
                lon = -70.6693,
            )
            assertEquals("-33.9", negativeCoords.queryParameter("lat"))
            assertEquals("-70.7", negativeCoords.queryParameter("lon"))

            val withoutCoords = SoulbeetApiClient.buildContextualMixesUrl(
                serverUrl = "https://music.example.com",
                localHour = 21,
                localWeekday = 7,
            )
            assertNull(withoutCoords.queryParameter("lat"))
            assertNull(withoutCoords.queryParameter("lon"))

            val partialCoords = SoulbeetApiClient.buildContextualMixesUrl(
                serverUrl = "https://music.example.com",
                localHour = 21,
                localWeekday = 7,
                lat = 45.8,
                lon = null,
            )
            assertNull(partialCoords.queryParameter("lat"))
            assertNull(partialCoords.queryParameter("lon"))

            val outOfRangeCoords = SoulbeetApiClient.buildContextualMixesUrl(
                serverUrl = "https://music.example.com",
                localHour = 21,
                localWeekday = 7,
                lat = 95.0,
                lon = 4.8,
            )
            assertNull(outOfRangeCoords.queryParameter("lat"))
            assertNull(outOfRangeCoords.queryParameter("lon"))

            val nanCoords = SoulbeetApiClient.buildContextualMixesUrl(
                serverUrl = "https://music.example.com",
                localHour = 21,
                localWeekday = 7,
                lat = Double.NaN,
                lon = 4.8,
            )
            assertNull(nanCoords.queryParameter("lat"))
            assertNull(nanCoords.queryParameter("lon"))
        } finally {
            Locale.setDefault(originalLocale)
        }
    }

    private fun sampleMix(
        slug: String,
        kind: String = "moment",
        offlinePriority: Boolean = false,
        trackCount: Int = 25,
        countryCode: String? = null,
        localPct: Int? = null,
        ownedPct: Int = 80,
    ): ContextualMixUi = ContextualMixUi(
        slug = slug,
        kind = kind,
        i18nKey = "mix.$kind.$slug",
        title = slug,
        subtitle = "Sample mix subtitle",
        countryCode = countryCode,
        localPct = localPct,
        ownedPct = ownedPct,
        offlinePriority = offlinePriority,
        excludeFromCoreTaste = false,
        steering = CultureSteeringOption.BALANCED,
        activeFrom = null,
        activeUntil = null,
        expiresAt = null,
        navidromePlaylistId = null,
        trackCount = trackCount,
        targetTracks = 25,
    )

    @Test
    fun classifyMixShelfPartitionsRightNowVsCollectionAccurately() {
        val rightNowCases = listOf(
            sampleMix("rainy_day", kind = "moment"),
            sampleMix("snow_day", kind = "moment"),
            sampleMix("storm_night", kind = "moment"),
            sampleMix("sunny_day", kind = "moment"),
            sampleMix("morning", kind = "moment"),
            sampleMix("focus", kind = "moment"),
            sampleMix("evening_unwind", kind = "moment"),
            sampleMix("dinner_groove", kind = "moment"),
            sampleMix("late_night", kind = "moment"),
            sampleMix("friday_night", kind = "moment"),
            sampleMix("sunday_morning", kind = "moment"),
            sampleMix("drive", kind = "moment", offlinePriority = true),
            sampleMix("autumn", kind = "seasonal"),
            sampleMix("custom_coding", kind = "custom"),
        )
        for (mix in rightNowCases) {
            assertEquals("Expected RIGHT_NOW for ${mix.slug}", MixShelfBucket.RIGHT_NOW, classifyMixShelf(mix))
        }

        val collectionCases = listOf(
            sampleMix("forgotten_gems", kind = "moment"),
            sampleMix("fresh_arrivals", kind = "moment"),
            sampleMix("decade_80s", kind = "moment"),
            sampleMix("decade_90s", kind = "moment"),
            sampleMix("decade_2000s", kind = "moment"),
            sampleMix("conservative", kind = "rolling"),
            sampleMix("comfort", kind = "rolling"),
            sampleMix("balanced", kind = "rolling"),
            sampleMix("weekly_radar", kind = "rolling"),
            sampleMix("adventurous", kind = "rolling"),
            sampleMix("deep_cuts", kind = "rolling"),
            sampleMix("custom_rolling", kind = "ROLLING"),
        )
        for (mix in collectionCases) {
            assertEquals("Expected COLLECTION for ${mix.slug}", MixShelfBucket.COLLECTION, classifyMixShelf(mix))
        }
    }

    @Test
    fun formatMixSleeveTagCoversAllCategoriesWithoutWeatherTelemetry() {
        assertEquals("1980S", formatMixSleeveTag(sampleMix("decade_80s")))
        assertEquals("1990S", formatMixSleeveTag(sampleMix("decade_90s")))
        assertEquals("2000S", formatMixSleeveTag(sampleMix("decade_2000s")))
        assertEquals("VAULT", formatMixSleeveTag(sampleMix("forgotten_gems")))
        assertEquals("NEW", formatMixSleeveTag(sampleMix("fresh_arrivals")))
        assertEquals("WEEKEND", formatMixSleeveTag(sampleMix("friday_night")))
        assertEquals("SUNDAY", formatMixSleeveTag(sampleMix("sunday_morning")))
        assertEquals("OFFLINE PRIORITY", formatMixSleeveTag(sampleMix("drive", offlinePriority = true)))
        assertEquals("SEASONAL", formatMixSleeveTag(sampleMix("winter_holiday", kind = "seasonal")))
        assertEquals("ROLLING", formatMixSleeveTag(sampleMix("balanced", kind = "rolling")))
        assertEquals("MOMENT", formatMixSleeveTag(sampleMix("evening_unwind", kind = "moment")))
        assertEquals("MIX", formatMixSleeveTag(sampleMix("late_coding", kind = "custom")))

        // Weather mixes stay clean editorial "MOMENT" tags with zero temperature or weather telemetry
        for (weatherSlug in listOf("rainy_day", "snow_day", "storm_night", "sunny_day")) {
            val tag = formatMixSleeveTag(sampleMix(weatherSlug, kind = "moment"))
            assertEquals("MOMENT", tag)
            assertFalse("Tag must not contain temperature symbols", tag.contains("°") || tag.contains("C") || tag.contains("F"))
        }
    }

    @Test
    fun mixSleeveSpecForMapsEveryBuiltinSlugToDedicatedNonFallbackMotif() {
        val builtinExpectations = mapOf(
            // Weather (4)
            "rainy_day" to MixMotif.RAINY_DAY,
            "snow_day" to MixMotif.SNOW_DAY,
            "storm_night" to MixMotif.STORM_NIGHT,
            "sunny_day" to MixMotif.SUNNY_DAY,
            // Moments & Weekdays (8)
            "drive" to MixMotif.DRIVE,
            "evening_unwind" to MixMotif.EVENING_UNWIND,
            "friday_night" to MixMotif.FRIDAY_NIGHT,
            "morning" to MixMotif.MORNING,
            "focus" to MixMotif.FOCUS,
            "dinner_groove" to MixMotif.DINNER_GROOVE,
            "late_night" to MixMotif.LATE_NIGHT,
            "sunday_morning" to MixMotif.SUNDAY_MORNING,
            // Collection & Decades (5)
            "forgotten_gems" to MixMotif.FORGOTTEN_GEMS,
            "fresh_arrivals" to MixMotif.FRESH_ARRIVALS,
            "decade_80s" to MixMotif.DECADE_80S,
            "decade_90s" to MixMotif.DECADE_90S,
            "decade_2000s" to MixMotif.DECADE_2000S,
            // Rolling (3 groups, 6 aliases)
            "conservative" to MixMotif.ROLLING_COMFORT,
            "comfort" to MixMotif.ROLLING_COMFORT,
            "balanced" to MixMotif.ROLLING_RADAR,
            "weekly_radar" to MixMotif.ROLLING_RADAR,
            "adventurous" to MixMotif.ROLLING_DEEP_CUTS,
            "deep_cuts" to MixMotif.ROLLING_DEEP_CUTS,
            // Seasonals (13 groups + aliases)
            "winter_holiday" to MixMotif.SEASONAL_WINTER_HOLIDAY,
            "noel" to MixMotif.SEASONAL_WINTER_HOLIDAY,
            "christmas" to MixMotif.SEASONAL_WINTER_HOLIDAY,
            "new_years_eve" to MixMotif.SEASONAL_NEW_YEARS_EVE,
            "nye" to MixMotif.SEASONAL_NEW_YEARS_EVE,
            "cozy_winter" to MixMotif.SEASONAL_COZY_WINTER,
            "lunar_new_year" to MixMotif.SEASONAL_LUNAR_NEW_YEAR,
            "valentines" to MixMotif.SEASONAL_VALENTINES,
            "carnival" to MixMotif.SEASONAL_CARNIVAL,
            "celtic_spring" to MixMotif.SEASONAL_CELTIC_SPRING,
            "spring" to MixMotif.SEASONAL_SPRING,
            "summer" to MixMotif.SEASONAL_SUMMER,
            "summer_solstice" to MixMotif.SEASONAL_SUMMER_SOLSTICE,
            "late_summer_reset" to MixMotif.SEASONAL_LATE_SUMMER_RESET,
            "autumn" to MixMotif.SEASONAL_AUTUMN,
            "halloween" to MixMotif.SEASONAL_HALLOWEEN,
        )

        for ((slug, expectedMotif) in builtinExpectations) {
            val spec = mixSleeveSpecFor(slug)
            assertNotEquals("Built-in slug $slug must not use FALLBACK", MixMotif.FALLBACK, spec.motif)
            assertEquals("Unexpected motif for $slug", expectedMotif, spec.motif)
            assertEquals("Case-insensitive lookup for $slug", expectedMotif, mixSleeveSpecFor("  ${slug.uppercase()}  ").motif)
        }

        // Decade watermarks match locked strings
        assertEquals("80s", mixSleeveSpecFor("decade_80s").decadeWatermark)
        assertEquals("90s", mixSleeveSpecFor("decade_90s").decadeWatermark)
        assertEquals("00s", mixSleeveSpecFor("decade_2000s").decadeWatermark)
        assertNull(mixSleeveSpecFor("rainy_day").decadeWatermark)

        // Unknown custom slug maps cleanly to FALLBACK
        assertEquals(MixMotif.FALLBACK, mixSleeveSpecFor("my_custom_mix").motif)
    }

    @Test
    fun mixSleeveHelpersNormalizePrefixesAreTurkishLocaleSafeAndSingularizeTracks() {
        val prev = Locale.getDefault()
        try {
            Locale.setDefault(Locale.forLanguageTag("tr-TR"))

            // Prefix stripping and Locale.ROOT lowercasing
            assertEquals("forgotten_gems", normalizeMixSlug("  mix.moment.forgotten_gems  "))
            assertEquals("winter_holiday", normalizeMixSlug("MIX.SEASONAL.WINTER_HOLIDAY"))
            assertEquals("balanced", normalizeMixSlug("mix.rolling.BALANCED"))
            assertEquals("friday_night", normalizeMixSlug("FRIDAY_NIGHT"))

            // classifyMixShelf under Turkish locale (uppercase 'I' in slugs and kind)
            assertEquals(
                MixShelfBucket.COLLECTION,
                classifyMixShelf(sampleMix("mix.moment.forgotten_gems", kind = "MOMENT")),
            )
            assertEquals(
                MixShelfBucket.COLLECTION,
                classifyMixShelf(sampleMix("MIX.MOMENT.FRESH_ARRIVALS", kind = "MOMENT")),
            )
            assertEquals(
                MixShelfBucket.COLLECTION,
                classifyMixShelf(sampleMix("mix.rolling.WEEKLY_RADAR", kind = "ROLLING")),
            )
            assertEquals(
                MixShelfBucket.RIGHT_NOW,
                classifyMixShelf(sampleMix("FRIDAY_NIGHT", kind = "MOMENT")),
            )
            assertEquals(
                MixShelfBucket.RIGHT_NOW,
                classifyMixShelf(sampleMix("WINTER_HOLIDAY", kind = "SEASONAL")),
            )

            // formatMixSleeveTag under Turkish locale
            assertEquals("VAULT", formatMixSleeveTag(sampleMix("mix.moment.forgotten_gems")))
            assertEquals("WEEKEND", formatMixSleeveTag(sampleMix("FRIDAY_NIGHT")))
            assertEquals("SEASONAL", formatMixSleeveTag(sampleMix("WINTER_HOLIDAY", kind = "SEASONAL")))
            assertEquals("ROLLING", formatMixSleeveTag(sampleMix("mix.rolling.BALANCED", kind = "ROLLING")))
            assertEquals("MOMENT", formatMixSleeveTag(sampleMix("mix.moment.RAINY_DAY", kind = "MOMENT")))

            // mixSleeveSpecFor under Turkish locale and prefixed slugs
            assertEquals(MixMotif.FORGOTTEN_GEMS, mixSleeveSpecFor("mix.moment.forgotten_gems").motif)
            assertEquals(MixMotif.FRIDAY_NIGHT, mixSleeveSpecFor("FRIDAY_NIGHT").motif)
            assertEquals(MixMotif.SEASONAL_WINTER_HOLIDAY, mixSleeveSpecFor("WINTER_HOLIDAY").motif)
            assertEquals(MixMotif.SEASONAL_WINTER_HOLIDAY, mixSleeveSpecFor("mix.seasonal.WINTER_HOLIDAY").motif)
            assertEquals(MixMotif.ROLLING_RADAR, mixSleeveSpecFor("mix.rolling.WEEKLY_RADAR").motif)

            // Singular track grammar + Locale.ROOT country code uppercasing ("in" -> "IN", not "İN")
            assertEquals(
                "1 TRACK",
                formatMixSleeveMeta(sampleMix("forgotten_gems", trackCount = 1), compact = true),
            )
            assertEquals(
                "1 TRACK · 60% IN",
                formatMixSleeveMeta(
                    sampleMix("WINTER_HOLIDAY", kind = "SEASONAL", trackCount = 1, countryCode = " in ", localPct = 60),
                    compact = false,
                ),
            )
            assertEquals(
                "0 TRACKS",
                formatMixSleeveMeta(sampleMix("forgotten_gems", trackCount = 0), compact = true),
            )
            assertEquals(
                "25 TRACKS · 80% LIBRARY",
                formatMixSleeveMeta(sampleMix("forgotten_gems", trackCount = 25, ownedPct = 80), compact = false),
            )
        } finally {
            Locale.setDefault(prev)
        }
    }

    @Test
    fun acquireTrackKeyPrefersMbidThenTrackIdThenNormalizedMetadata() {
        val prev = Locale.getDefault()
        try {
            Locale.setDefault(Locale.forLanguageTag("tr-TR"))

            val studio = acquireTrackKey(
                mbid = "11111111-1111-1111-1111-111111111111",
                artist = "Blue Öyster Cult",
                title = "(Don't Fear) The Reaper",
                album = "Agents of Fortune",
                trackId = "dz-100",
            )
            val live = acquireTrackKey(
                mbid = "22222222-2222-2222-2222-222222222222",
                artist = "Blue Öyster Cult",
                title = "(Don't Fear) The Reaper",
                album = "Some Enchanted Evening",
                trackId = "dz-200",
            )
            assertNotEquals(studio, live)
            assertEquals("mbid:11111111-1111-1111-1111-111111111111", studio)

            // Deezer tracks have empty mbid; non-empty trackId must keep them collision-free.
            val deezerStudio = org.soulbeet.core.FfiOnlineTrackMatch(
                id = "DEEZER:12345",
                mbid = "",
                releaseMbid = null,
                title = "Instant Crush",
                artist = "Daft Punk",
                artistId = "27",
                album = "Random Access Memories",
                albumId = "6575789",
                durationSecs = 337u,
                year = 2013u,
                coverUrl = null,
                variantLabel = null,
                provider = "deezer",
            )
            val deezerRadioEdit = deezerStudio.copy(id = "DEEZER:67890")
            assertEquals("id:deezer:12345", acquireTrackKey(deezerStudio))
            assertNotEquals(acquireTrackKey(deezerStudio), acquireTrackKey(deezerRadioEdit))

            // Fallback to Unicode Locale.ROOT artist::title::album when both mbid and trackId are blank.
            val fallbackA = acquireTrackKey(
                mbid = "  ",
                artist = "Iggy Pop",
                title = "INSTANT",
                album = "Agents of Fortune",
                trackId = "  ",
            )
            val fallbackB = acquireTrackKey(
                mbid = null,
                artist = "Iggy Pop",
                title = "INSTANT",
                album = "Greatest Hits",
                trackId = null,
            )
            assertEquals("iggy pop::instant::agents of fortune", fallbackA)
            assertNotEquals(fallbackA, fallbackB)
        } finally {
            Locale.setDefault(prev)
        }
    }

    @Test
    fun mergeSearchResultsPreservesBothLocalAndRemoteWithoutStaleOverwrite() {
        val localTrack = org.soulbeet.core.FfiTrack(
            id = "loc-1",
            title = "Get Lucky",
            artistId = "ar-1",
            artistName = "Daft Punk",
            albumId = "al-1",
            albumName = "Random Access Memories",
            trackNumber = 8L,
            discNumber = 1L,
            durationSecs = 369L,
            year = 2013L,
            genre = "Electronic",
            bitRate = 320L,
            suffix = "flac",
            contentType = "audio/flac",
            sizeBytes = null,
            coverArtId = null,
            path = null,
            starred = false,
            userRating = 0L,
            playCount = 0L,
            lastPlayedAt = null,
            musicbrainzId = null,
            isDiscovery = false,
            rgTrackGain = null,
            rgAlbumGain = null,
            rgTrackPeak = null,
            rgAlbumPeak = null,
            updatedAt = 0L,
        )
        val local = org.soulbeet.core.FfiSearchResults(
            query = "daft punk",
            offlineOnly = false,
            elapsedMs = 2uL,
            localTracks = listOf(localTrack),
            localAlbums = emptyList(),
            localArtists = emptyList(),
            onlineTracks = emptyList(),
            onlineAlbums = emptyList(),
            onlineArtists = emptyList(),
            remoteProvider = null,
            remoteFallbackUsed = false,
        )
        val remoteTrack = org.soulbeet.core.FfiOnlineTrackMatch(
            id = "dz-999",
            mbid = "",
            releaseMbid = null,
            title = "Instant Crush",
            artist = "Daft Punk",
            artistId = "27",
            album = "Random Access Memories",
            albumId = "6575789",
            durationSecs = 337u,
            year = 2013u,
            coverUrl = "https://example.com/cover.jpg",
            variantLabel = "Live",
            provider = "deezer",
        )
        val remote = org.soulbeet.core.FfiRemoteCatalogResults(
            query = "daft punk",
            provider = "deezer",
            fallbackUsed = false,
            tracks = listOf(remoteTrack),
            albums = emptyList(),
            artists = emptyList(),
        )

        // Local arrives first, then remote merges in while keeping local tracks.
        val mergedAfterRemote = mergeRemoteCatalogResults(local, "daft punk", remote)
        assertEquals(1, mergedAfterRemote.localTracks.size)
        assertEquals(1, mergedAfterRemote.onlineTracks.size)
        assertEquals("deezer", mergedAfterRemote.remoteProvider)
        assertFalse(mergedAfterRemote.remoteFallbackUsed)

        // If local completes after remote for the same query, online results remain intact.
        val mergedAfterLateLocal = mergeLocalSearchResults(mergedAfterRemote, local, isOfflineOnly = false)
        assertEquals(1, mergedAfterLateLocal.localTracks.size)
        assertEquals(1, mergedAfterLateLocal.onlineTracks.size)
        assertEquals("deezer", mergedAfterLateLocal.remoteProvider)

        // Switching to a new query drops previous remote results cleanly.
        val newQueryLocal = local.copy(query = "boards of canada", localTracks = emptyList())
        val afterNewQuery = mergeLocalSearchResults(mergedAfterRemote, newQueryLocal, isOfflineOnly = false)
        assertTrue(afterNewQuery.onlineTracks.isEmpty())
        assertNull(afterNewQuery.remoteProvider)
    }

    @Test
    fun remoteCatalogFormattingHelpersHandleFansYearsAndAlbumMeta() {
        assertNull(formatFanCount(null))
        assertNull(formatFanCount(0uL))
        assertEquals("1 fan", formatFanCount(1uL))
        assertEquals("842 fans", formatFanCount(842uL))
        assertEquals("12K fans", formatFanCount(12_000uL))
        assertEquals("48.5K fans", formatFanCount(48_500uL))
        assertEquals("2M fans", formatFanCount(2_000_000uL))
        assertEquals("4.3M fans", formatFanCount(4_300_000uL))

        assertEquals("2013", formatReleaseYear("2013-05-17"))
        assertEquals("1997", formatReleaseYear("1997"))
        assertNull(formatReleaseYear("  "))
        assertNull(formatReleaseYear("abcd-01-01"))

        val album = org.soulbeet.core.FfiOnlineAlbumMatch(
            id = "al-1",
            title = "Random Access Memories",
            artist = "Daft Punk",
            artistId = "27",
            releaseDate = "2013-05-17",
            coverUrl = null,
            mbid = null,
            releaseTypes = listOf("Album"),
            trackCount = 13u,
            provider = "deezer",
        )
        assertEquals("2013 · Album · 13 tracks", formatRemoteAlbumMeta(album))
        assertEquals("2013 · 1 track", formatRemoteAlbumMeta(album.copy(releaseTypes = emptyList(), trackCount = 1u)))
    }

    @Test
    fun downloadAlbumQueuedMessageUsesHumanReadableTitleWithoutRawBatchId() {
        assertEquals(
            "Queued \"Random Access Memories\" for download",
            formatDownloadAlbumQueuedMessage("Random Access Memories"),
        )
        assertEquals(
            "Queued \"Agents of Fortune\" for download",
            formatDownloadAlbumQueuedMessage("  Agents of Fortune  "),
        )
        assertEquals(
            "Queued album for download",
            formatDownloadAlbumQueuedMessage("   "),
        )
    }

    @Test
    fun mixSleeveMotifsUseMeetViewBoxWithoutHeroVerticalCropping() {
        val wideSeasonalAndFallback = listOf(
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
        )
        assertEquals(19, wideSeasonalAndFallback.size)
        for (motif in wideSeasonalAndFallback) {
            val vb = motifViewBoxSpecFor(motif)
            assertEquals("Expected 240 viewBox width for $motif", 240f, vb.width, 0f)
            assertEquals("Expected 200 viewBox height for $motif", 200f, vb.height, 0f)
            assertEquals("Expected MEET mode for $motif", ViewBoxScaleMode.MEET, vb.scaleMode)
        }

        val stormVb = motifViewBoxSpecFor(MixMotif.STORM_NIGHT)
        assertEquals("Expected 320 viewBox width for STORM_NIGHT", 320f, stormVb.width, 0f)
        assertEquals("Expected 180 viewBox height for STORM_NIGHT", 180f, stormVb.height, 0f)
        assertEquals("Expected MEET mode for STORM_NIGHT", ViewBoxScaleMode.MEET, stormVb.scaleMode)

        val collectionAndDecades = listOf(
            MixMotif.FORGOTTEN_GEMS,
            MixMotif.DECADE_80S,
            MixMotif.DECADE_90S,
            MixMotif.DECADE_2000S,
        )
        for (motif in collectionAndDecades) {
            val vb = motifViewBoxSpecFor(motif)
            assertEquals("Expected 260 viewBox width for $motif", 260f, vb.width, 0f)
            assertEquals("Expected 260 viewBox height for $motif", 260f, vb.height, 0f)
            assertEquals("Expected MEET mode for $motif", ViewBoxScaleMode.MEET, vb.scaleMode)
        }

        val centeredCollectionAndRolling = listOf(
            MixMotif.FRESH_ARRIVALS,
            MixMotif.ROLLING_COMFORT,
            MixMotif.ROLLING_RADAR,
            MixMotif.ROLLING_DEEP_CUTS,
        )
        for (motif in centeredCollectionAndRolling) {
            val vb = motifViewBoxSpecFor(motif)
            assertEquals("Expected 260 viewBox width for $motif", 260f, vb.width, 0f)
            assertEquals("Expected 212 viewBox height for $motif", 212f, vb.height, 0f)
            assertEquals("Expected -18 viewY for $motif", -18f, vb.viewY, 0f)
            assertEquals("Expected MEET mode for $motif", ViewBoxScaleMode.MEET, vb.scaleMode)
        }
    }

    @Test
    fun updatedMixSleevePalettesAndHeroAdaptiveScrimMatchWebTokens() {
        // Spot-check updated palettes mirrored from ui/src/components/mix_sleeve_card.rs
        assertEquals(androidx.compose.ui.graphics.Color(0xFF341926), mixSleeveSpecFor("morning").gradientStart)
        assertEquals(androidx.compose.ui.graphics.Color(0xFF5EEAD4), mixSleeveSpecFor("focus").pillForeground)
        assertEquals(androidx.compose.ui.graphics.Color(0xFF33FFB0), mixSleeveSpecFor("conservative").pillForeground)
        assertEquals(androidx.compose.ui.graphics.Color(0xFFF472F4), mixSleeveSpecFor("balanced").pillForeground)
        assertEquals(androidx.compose.ui.graphics.Color(0xFF2C1220), mixSleeveSpecFor("winter_holiday").gradientStart)
        assertEquals(androidx.compose.ui.graphics.Color(0xFFF0ABFC), mixSleeveSpecFor("late_summer_reset").pillForeground)

        // Procedural hero scrim stays luminous on the right edge with no heavy vertical wash
        val proceduralScrim = seasonalHeroScrimSpec(hasPhotoArt = false, isOled = false)
        assertEquals(0.80f, proceduralScrim.horizontalStops.first().second, 0.001f)
        assertEquals(0.06f, proceduralScrim.horizontalStops.last().second, 0.001f)
        assertNull(proceduralScrim.verticalStops)

        // Photographic hero scrim uses the heavier dual horizontal + bottom vertical scrim
        val photoScrim = seasonalHeroScrimSpec(hasPhotoArt = true, isOled = false)
        assertEquals(0.94f, photoScrim.horizontalStops.first().second, 0.001f)
        assertEquals(0.48f, photoScrim.horizontalStops.last().second, 0.001f)
        assertTrue(photoScrim.verticalStops != null && photoScrim.verticalStops!!.last().second >= 0.90f)
    }

    @Test
    fun playlistMutationResultParsingAndContainerKindGuards() {
        val client = SoulbeetApiClient()
        val parsed = client.parsePlaylistMutationResult(
            JSONObject(
                """{"id":"pl-42","name":"Late Night","comment":"Chill beats","public":false,"song_count":14,"duration":3210}""",
            ),
        )
        assertEquals("pl-42", parsed.id)
        assertEquals("Late Night", parsed.name)
        assertEquals("Chill beats", parsed.comment)
        assertFalse(parsed.public)
        assertEquals(14, parsed.songCount)
        assertEquals(3210, parsed.duration)

        val userPlaylist = ContainerDetailUi(
            id = "pl-42",
            kind = ContainerKind.USER_PLAYLIST,
            title = "Late Night",
            subtitle = "14 tracks",
            comment = "Chill beats",
            coverArtId = null,
            pinTarget = null,
            isPinned = false,
            tracks = emptyList(),
        )
        assertTrue(userPlaylist.isStaticUserPlaylist)
        assertFalse(userPlaylist.isSmartOrSystemPlaylist)

        val smartPlaylist = userPlaylist.copy(kind = ContainerKind.SMART_PLAYLIST)
        assertFalse(smartPlaylist.isStaticUserPlaylist)
        assertTrue(smartPlaylist.isSmartOrSystemPlaylist)

        val albumContainer = userPlaylist.copy(kind = ContainerKind.ALBUM)
        assertFalse(albumContainer.isStaticUserPlaylist)
        assertFalse(albumContainer.isSmartOrSystemPlaylist)
    }

    @Test
    fun playlistSleeveResolutionAndCleanFallbackInitialsHandleSmartPlaylists() {
        // Explicit slugs resolve to canonical sleeve slugs.
        assertEquals("winter_holiday", resolvePlaylistSleeveSlug("Custom Name", slug = "mix.seasonal.winter_holiday"))
        assertEquals("drive_mix", resolvePlaylistSleeveSlug("My Commute", slug = "drive_mix"))
        assertEquals(MixMotif.DRIVE, mixSleeveSpecFor("drive_mix").motif)

        // Curated mix titles resolve even without explicit slug.
        assertEquals("weekly_radar", resolvePlaylistSleeveSlug("Fresh Picks", slug = null, kind = "discovery"))
        assertEquals("fresh_arrivals", resolvePlaylistSleeveSlug("Fresh Arrivals", slug = null, kind = "moment"))
        assertEquals("comfort", resolvePlaylistSleeveSlug("Comfort Zone", slug = null, kind = "discovery"))
        assertEquals("deep_cuts", resolvePlaylistSleeveSlug("Deep Cuts", slug = null, kind = "discovery"))
        assertEquals("weekly_radar", resolvePlaylistSleeveSlug("Weekly Radar", slug = null, kind = "discovery"))
        assertEquals("winter_holiday", resolvePlaylistSleeveSlug("Noël à la Française", slug = null, kind = "seasonal"))
        assertEquals("winter_holiday", resolvePlaylistSleeveSlug("Christmas Mix", slug = null, kind = "seasonal"))
        assertEquals("winter_holiday", resolvePlaylistSleeveSlug("Holiday Mix", slug = null, kind = "seasonal"))
        assertEquals("drive", resolvePlaylistSleeveSlug("Drive Mix", slug = null, kind = "moment"))
        assertEquals("friday_night", resolvePlaylistSleeveSlug("Weekend Warmup", slug = null, kind = "moment"))
        assertEquals("friday_night", resolvePlaylistSleeveSlug("Friday Night Warmup", slug = null, kind = "moment"))

        // Custom smart playlists and personal user playlists return null so they show real 2x2 art or emblem.
        assertNull(resolvePlaylistSleeveSlug("[T] 3+ Stars - Random", slug = null, kind = "smart"))
        assertNull(resolvePlaylistSleeveSlug("[T] 3+ Stars - Rotation 2 days", slug = null, kind = "smart"))
        assertNull(resolvePlaylistSleeveSlug("Road Trip", slug = null, kind = "user"))
        assertNull(resolvePlaylistSleeveSlug("Summer Holiday Roadtrip", slug = null, kind = "user"))
        assertNull(resolvePlaylistSleeveSlug("Noel Gallagher Essentials", slug = null, kind = "user"))

        // Clean fallback monogram strips leading bracket tags and punctuation (never '[').
        assertEquals("3", extractCleanFallbackInitial("[T] 3+ Stars - Random"))
        assertEquals("A", extractCleanFallbackInitial("...And Justice for All"))
        assertEquals("D", extractCleanFallbackInitial("Daft Punk"))
        assertNull(extractCleanFallbackInitial("   "))
        assertNull(extractCleanFallbackInitial("[ ] ---"))
    }

    @Test
    fun pinDownloadProgressAndTypedUiNoticeWorkCleanly() {
        assertNull(PinDownloadProgress(completed = 0, total = 0).fraction)
        assertEquals(0.08f, PinDownloadProgress(completed = 0, total = 10).fraction!!, 0.0001f)
        assertEquals(0.5f, PinDownloadProgress(completed = 5, total = 10).fraction!!, 0.0001f)
        assertEquals(1.0f, PinDownloadProgress(completed = 12, total = 10).fraction!!, 0.0001f)

        val benignSuccessWithErrorInTitle = UiNotice(
            message = "Deleted playlist \"Error 404\"",
            isError = false,
        )
        assertFalse(benignSuccessWithErrorInTitle.isError)
        assertEquals("Deleted playlist \"Error 404\"", AppUiState(notice = benignSuccessWithErrorInTitle).snackbarMessage)

        val ownershipGuardNotice = UiNotice(
            message = "Only playlists you own can be edited",
            isError = true,
        )
        assertTrue(ownershipGuardNotice.isError)
        assertEquals("Only playlists you own can be edited", AppUiState(notice = ownershipGuardNotice).snackbarMessage)
        assertNull(AppUiState(notice = null).snackbarMessage)
    }

    @Test
    fun playlistOwnershipGuardFiltersEditablePlaylistsAndChecksOwner() {
        val base = FfiPlaylist(
            id = "pl-1",
            name = "My Mix",
            comment = null,
            owner = "alice",
            songCount = 5L,
            durationSecs = 1200L,
            coverArtId = null,
            isSmart = false,
            kind = "user",
            slug = null,
            changedAt = null,
            updatedAt = 0L,
        )
        val ownCaseInsensitive = base.copy(id = "pl-2", owner = "ALICE")
        val unattributed = base.copy(id = "pl-3", owner = null)
        val otherUsersPublic = base.copy(id = "pl-4", owner = "bob")
        val smartPl = base.copy(id = "pl-5", isSmart = true)
        val discoveryPl = base.copy(id = "pl-6", kind = "discovery", isSmart = true)

        assertTrue(isOwnedStaticUserPlaylist(base, "alice"))
        assertTrue(isOwnedStaticUserPlaylist(ownCaseInsensitive, "alice"))
        assertTrue(isOwnedStaticUserPlaylist(unattributed, "alice"))
        assertTrue(isOwnedStaticUserPlaylist(otherUsersPublic, ""))
        assertFalse(isOwnedStaticUserPlaylist(otherUsersPublic, "alice"))
        assertFalse(isOwnedStaticUserPlaylist(smartPl, "alice"))
        assertFalse(isOwnedStaticUserPlaylist(discoveryPl, "alice"))

        val state = AppUiState(
            config = PersistedAppConfig(username = "alice"),
            playlists = listOf(base, ownCaseInsensitive, unattributed, otherUsersPublic, smartPl, discoveryPl),
        )
        assertEquals(listOf("pl-1", "pl-2", "pl-3"), state.editableUserPlaylists.map { it.id })
        assertEquals(listOf("pl-1", "pl-2", "pl-3", "pl-4", "pl-5"), state.userPlaylists.map { it.id })
    }
}
