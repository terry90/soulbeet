package org.soulbeet.app

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.DiscoveryCacheStore
import org.soulbeet.app.data.MIN_DECADE_TRACKS
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.TasteIslandMetaUi
import org.soulbeet.app.data.decadeDisplayLabel
import org.soulbeet.app.data.formatDiscoverUpdatedLabel
import org.soulbeet.app.data.friendlyDiscoveryProfileLabel
import org.soulbeet.app.data.partitionDiscoverMixes
import org.soulbeet.app.ui.components.formatMixSleeveTag
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.mixSleeveSpecFor
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class DiscoverUnclutterTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    private val apiClient = SoulbeetApiClient()

    private fun mix(
        slug: String,
        kind: String = "moment",
        title: String = slug,
        trackCount: Int = 25,
        isPreparing: Boolean = false,
        tasteIsland: TasteIslandMetaUi? = null,
    ): ContextualMixUi = ContextualMixUi(
        slug = slug,
        kind = kind,
        i18nKey = "mix.$kind.$slug",
        title = title,
        subtitle = "Sample subtitle",
        countryCode = if (kind == "seasonal") "FR" else null,
        localPct = if (kind == "seasonal") 25 else null,
        ownedPct = if (kind == "rolling") 0 else 80,
        offlinePriority = slug == "drive",
        excludeFromCoreTaste = kind == "seasonal" || tasteIsland?.specialty != null,
        steering = CultureSteeringOption.BALANCED,
        activeFrom = null,
        activeUntil = null,
        expiresAt = null,
        navidromePlaylistId = "pl-$slug",
        trackCount = trackCount,
        targetTracks = 25,
        preparationState = if (isPreparing) "preparing" else null,
        tasteIsland = tasteIsland,
    )

    @Test
    fun parseContextualMixParsesTasteIslandMetadataAndCleanTitles() {
        val coreJson = JSONObject(
            """
            {
              "slug": "taste_island_core_2",
              "kind": "moment",
              "i18n_key": "mix.taste_island.core",
              "owned_pct": 100,
              "offline_priority": false,
              "exclude_from_core_taste": false,
              "track_count": 30,
              "target_tracks": 30,
              "taste_island": {
                "island_index": 2,
                "specialty": null,
                "anchor_artists": ["Radiohead", "Blur", "Oasis"],
                "top_tags": ["Indie Rock", "Britpop"],
                "pool_size": 84,
                "avg_bpm": 118,
                "avg_energy_pct": 64
              }
            }
            """.trimIndent(),
        )

        val core = apiClient.parseContextualMix(coreJson)
        assertTrue(core.isTasteIsland)
        assertFalse(core.isSpecialtyTasteIsland)
        assertEquals("Daily Mix 2", core.title)
        assertEquals("Radiohead, Blur, Oasis", core.subtitle)
        assertEquals("DAILY MIX", formatMixSleeveTag(core))
        val meta = core.tasteIsland
        assertNotNull(meta)
        assertEquals(2, meta!!.islandIndex)
        assertNull(meta.specialty)
        assertEquals(listOf("Radiohead", "Blur", "Oasis"), meta.anchorArtists)
        assertEquals(listOf("Indie Rock", "Britpop"), meta.topTags)
        assertEquals(84, meta.poolSize)

        val musicalJson = JSONObject(
            """
            {
              "slug": "taste_island_specialty_musical",
              "kind": "moment",
              "i18n_key": "mix.taste_island.specialty.musical",
              "owned_pct": 100,
              "track_count": 24,
              "target_tracks": 30,
              "taste_island": {
                "island_index": 0,
                "specialty": "musical",
                "anchor_artists": ["Lin-Manuel Miranda", "Stephen Schwartz"],
                "top_tags": ["Musical", "Soundtrack"],
                "pool_size": 42
              }
            }
            """.trimIndent(),
        )
        val musical = apiClient.parseContextualMix(musicalJson)
        assertTrue(musical.isTasteIsland)
        assertTrue(musical.isSpecialtyTasteIsland)
        assertEquals("Musicals & Showtunes", musical.title)
        assertEquals("Lin-Manuel Miranda, Stephen Schwartz", musical.subtitle)
        assertEquals("SPECIALTY", formatMixSleeveTag(musical))
        assertEquals("musical", musical.tasteIsland?.specialty)

        // Non-island mix without taste_island field parses with null tasteIsland.
        val momentJson = JSONObject(
            """
            {
              "slug": "drive",
              "kind": "moment",
              "i18n_key": "mix.moment.drive",
              "owned_pct": 75,
              "offline_priority": true,
              "track_count": 35,
              "target_tracks": 35
            }
            """.trimIndent(),
        )
        val drive = apiClient.parseContextualMix(momentJson)
        assertFalse(drive.isTasteIsland)
        assertFalse(drive.isSpecialtyTasteIsland)
        assertNull(drive.tasteIsland)
    }

    @Test
    fun discoveryCacheStoreRoundTripsTasteIslandAndReadsLegacyJsonWithoutIt() {
        val cacheFile = File(tempFolder.root, "discover_cache_islands.json")
        val store = DiscoveryCacheStore(cacheFile)

        val core1 = mix(
            slug = "taste_island_core_1",
            title = "Daily Mix 1",
            trackCount = 30,
            tasteIsland = TasteIslandMetaUi(
                islandIndex = 1,
                specialty = null,
                anchorArtists = listOf("Bon Iver", "Ben Howard"),
                topTags = listOf("Indie Folk", "Acoustic"),
                poolSize = 112,
            ),
        )
        val holiday = mix(
            slug = "taste_island_specialty_holiday",
            title = "Holiday & Christmas",
            trackCount = 25,
            tasteIsland = TasteIslandMetaUi(
                islandIndex = 0,
                specialty = "holiday",
                anchorArtists = listOf("Vince Guaraldi", "Oscar Peterson"),
                topTags = listOf("Jazz", "Holiday"),
                poolSize = 60,
            ),
        )
        val drive = mix(slug = "drive", title = "Drive Mix", trackCount = 35, tasteIsland = null)

        store.saveMixes("https://music.local", "doc", listOf(core1, holiday, drive))
        val loaded = store.load("https://music.local", "doc").mixes
        assertNotNull(loaded)
        assertEquals(listOf(core1, holiday, drive), loaded)

        // Legacy cached JSON missing the taste_island key still deserializes cleanly.
        cacheFile.writeText(
            """
            {
              "version": 1,
              "server_url": "https://music.local",
              "username": "doc",
              "mixes": [
                {
                  "slug": "morning",
                  "kind": "moment",
                  "i18n_key": "mix.moment.morning",
                  "title": "Morning Lift",
                  "subtitle": "Warm grooves",
                  "owned_pct": 75,
                  "offline_priority": false,
                  "exclude_from_core_taste": false,
                  "steering": "balanced",
                  "track_count": 20,
                  "target_tracks": 25
                }
              ],
              "culture_profile": null
            }
            """.trimIndent(),
            Charsets.UTF_8,
        )
        val legacyLoaded = store.load("https://music.local", "doc").mixes
        assertEquals(1, legacyLoaded?.size)
        assertEquals("morning", legacyLoaded?.single()?.slug)
        assertNull(legacyLoaded?.single()?.tasteIsland)
        assertFalse(legacyLoaded!!.single().isTasteIsland)
    }

    @Test
    fun partitionDiscoverMixesEnforcesTop3MomentsDailyMixSplitAndDecadeGating() {
        val allMixes = listOf(
            mix("winter_holiday", kind = "seasonal", title = "Christmas Mix", trackCount = 25),
            mix("morning", kind = "moment", title = "Morning Lift", trackCount = 30),
            mix("focus", kind = "moment", title = "Deep Focus", trackCount = 30),
            mix("rainy_day", kind = "moment", title = "Rainy Day", trackCount = 30),
            mix("drive", kind = "moment", title = "Drive Mix", trackCount = 35),
            mix("evening_unwind", kind = "moment", title = "Evening Unwind", trackCount = 30),
            mix("forgotten_gems", kind = "moment", title = "Forgotten Gems", trackCount = 45),
            mix("fresh_arrivals", kind = "moment", title = "Fresh Arrivals", trackCount = 33),
            mix("decade_80s", kind = "moment", title = "80s Wave", trackCount = MIN_DECADE_TRACKS - 1),
            mix("decade_90s", kind = "moment", title = "90s Mix", trackCount = MIN_DECADE_TRACKS),
            mix("decade_2000s", kind = "moment", title = "2000s Mix", trackCount = 47),
            mix(
                "taste_island_core_2",
                kind = "moment",
                title = "Daily Mix 2",
                trackCount = 30,
                tasteIsland = TasteIslandMetaUi(islandIndex = 2, anchorArtists = listOf("Blur")),
            ),
            mix(
                "taste_island_core_1",
                kind = "moment",
                title = "Daily Mix 1",
                trackCount = 30,
                tasteIsland = TasteIslandMetaUi(islandIndex = 1, anchorArtists = listOf("Radiohead")),
            ),
            mix(
                "taste_island_specialty_kids",
                kind = "moment",
                title = "Kids & Family",
                trackCount = 20,
                tasteIsland = TasteIslandMetaUi(islandIndex = 0, specialty = "kids"),
            ),
            mix("adventurous", kind = "rolling", title = "Deep Cuts", trackCount = 19),
            mix("conservative", kind = "rolling", title = "Comfort Zone", trackCount = 21),
            mix("balanced", kind = "rolling", title = "Fresh Picks", trackCount = 19),
        )

        val sections = partitionDiscoverMixes(allMixes)

        // Seasonal hero only picks seasonal mixes.
        assertEquals("winter_holiday", sections.seasonalHero?.slug)

        // All moments exclude taste islands and vault built-ins.
        assertEquals(
            listOf("morning", "focus", "rainy_day", "drive", "evening_unwind"),
            sections.allActiveMoments.map { it.slug },
        )

        // Top 3 Right Now moments prioritize Drive -> active Weather -> primary Time-of-Day.
        assertEquals(
            listOf("drive", "rainy_day", "morning"),
            sections.topRightNowMoments.map { it.slug },
        )

        // Daily mixes split into sorted Core and Specialty.
        assertTrue(sections.hasDailyMixes)
        assertEquals(
            listOf("taste_island_core_1", "taste_island_core_2"),
            sections.coreDailyMixes.map { it.slug },
        )
        assertEquals(
            listOf("taste_island_specialty_kids"),
            sections.specialtyDailyMixes.map { it.slug },
        )

        // Rolling mixes ordered Fresh Picks -> Comfort Zone -> Deep Cuts.
        assertEquals(
            listOf("balanced", "conservative", "adventurous"),
            sections.rollingMixes.map { it.slug },
        )

        // Vault built-ins + decade >= 10 gating (80s with 9 tracks is silently hidden).
        assertEquals("forgotten_gems", sections.forgottenGems?.slug)
        assertEquals("fresh_arrivals", sections.freshArrivals?.slug)
        assertEquals(
            listOf("decade_90s", "decade_2000s"),
            sections.qualifyingDecades.map { it.slug },
        )
        assertEquals("1990s", decadeDisplayLabel("decade_90s"))
        assertEquals("2000s", decadeDisplayLabel("decade_2000s"))

        // Starter library with no taste islands and < 10 decade tracks silently omits both.
        val starter = partitionDiscoverMixes(
            listOf(
                mix("drive", kind = "moment", trackCount = 15),
                mix("decade_80s", kind = "moment", trackCount = 4),
                mix("decade_90s", kind = "moment", trackCount = 9),
            ),
        )
        assertNull(starter.seasonalHero)
        assertFalse(starter.hasDailyMixes)
        assertTrue(starter.qualifyingDecades.isEmpty())
        assertFalse(starter.hasVaultContent)
    }

    @Test
    fun dailyMixPalettesAreDistinctAndActiveSlugDoesNotConflateIslands() {
        val slugs = listOf(
            "taste_island_core_1",
            "taste_island_core_2",
            "taste_island_core_3",
            "taste_island_core_4",
            "taste_island_core_5",
            "taste_island_core_6",
            "taste_island_specialty_musical",
            "taste_island_specialty_holiday",
            "taste_island_specialty_kids",
        )
        val startColors = slugs.map { mixSleeveSpecFor(it).gradientStart }.toSet()
        assertEquals(slugs.size, startColors.size)

        assertTrue(isActiveMixSlug("taste_island_core_1", "taste_island_core_1"))
        assertFalse(isActiveMixSlug("taste_island_core_1", "taste_island_core_2"))
        assertFalse(isActiveMixSlug("taste_island_core_1", "taste_island_specialty_holiday"))
        assertNotEquals(
            mixSleeveSpecFor("taste_island_core_1").pillForeground,
            mixSleeveSpecFor("taste_island_core_2").pillForeground,
        )
    }

    @Test
    fun updatedLabelAndFriendlyProfileLabelsFormatCleanly() {
        val now = 1_700_000_000_000L
        assertEquals("Refreshing...", formatDiscoverUpdatedLabel(now, nowMs = now, isRefreshing = true))
        assertEquals("Offline cache", formatDiscoverUpdatedLabel(now, nowMs = now, isOfflineOnly = true))
        assertEquals("Updated just now", formatDiscoverUpdatedLabel(now - 20_000L, nowMs = now))
        assertEquals("Updated 5m ago", formatDiscoverUpdatedLabel(now - 5 * 60_000L, nowMs = now))
        assertEquals("Updated 2h ago", formatDiscoverUpdatedLabel(now - 2 * 3_600_000L, nowMs = now))

        assertEquals("Fresh Picks", friendlyDiscoveryProfileLabel("Balanced"))
        assertEquals("Comfort Zone", friendlyDiscoveryProfileLabel("Conservative"))
        assertEquals("Deep Cuts", friendlyDiscoveryProfileLabel("Adventurous"))
    }

    @Test
    fun resolvePlaylistSleeveSlugRoutesDailyMixesAndSpecialtiesBeforeSeasonalChristmas() {
        assertEquals("taste_island_core_1", resolvePlaylistSleeveSlug(name = "Daily Mix 1"))
        assertEquals("taste_island_core_2", resolvePlaylistSleeveSlug(name = "Daily Mix 2"))
        assertEquals("taste_island_core_3", resolvePlaylistSleeveSlug(name = "Daily Mix 3"))
        assertEquals("taste_island_core_4", resolvePlaylistSleeveSlug(name = "Daily Mix 4"))
        assertEquals("taste_island_core_5", resolvePlaylistSleeveSlug(name = "Daily Mix 5"))
        assertEquals("taste_island_core_6", resolvePlaylistSleeveSlug(name = "Daily Mix 6"))
        assertEquals(
            "taste_island_specialty_holiday",
            resolvePlaylistSleeveSlug(name = "Holiday & Christmas"),
        )
        assertEquals(
            "taste_island_specialty_musical",
            resolvePlaylistSleeveSlug(name = "Musicals & Showtunes"),
        )
        assertEquals(
            "taste_island_specialty_kids",
            resolvePlaylistSleeveSlug(name = "Kids & Family"),
        )
        // Seasonal Christmas playlist still routes to winter_holiday.
        assertEquals("winter_holiday", resolvePlaylistSleeveSlug(name = "Christmas Mix"))
    }
}
