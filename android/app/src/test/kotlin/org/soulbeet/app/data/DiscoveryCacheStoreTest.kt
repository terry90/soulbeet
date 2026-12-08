package org.soulbeet.app.data

import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class DiscoveryCacheStoreTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    private fun newStore(fileName: String = "discovery_cache.json"): Pair<DiscoveryCacheStore, File> {
        val file = File(tempFolder.root, fileName)
        return DiscoveryCacheStore(file) to file
    }

    private fun sampleMixes(): List<ContextualMixUi> = listOf(
        ContextualMixUi(
            slug = "winter_holiday",
            kind = "seasonal",
            i18nKey = "mix.seasonal.winter_holiday",
            title = "Christmas Mix",
            subtitle = "Festive favorites & classics, blended to your taste.",
            countryCode = "FR",
            localPct = 42,
            ownedPct = 80,
            offlinePriority = true,
            excludeFromCoreTaste = true,
            steering = CultureSteeringOption.MORE_LOCAL,
            activeFrom = "2026-12-01T00:00:00Z",
            activeUntil = "2026-12-26T23:59:59Z",
            expiresAt = "2026-12-27T00:00:00Z",
            navidromePlaylistId = "pl-xmas-123",
            trackCount = 24,
            targetTracks = 30,
        ),
        ContextualMixUi(
            slug = "late_night",
            kind = "moment",
            i18nKey = "mix.moment.late_night",
            title = "Late Night",
            subtitle = "Low-lit dream pop and midnight cuts.",
            countryCode = null,
            localPct = null,
            ownedPct = 65,
            offlinePriority = false,
            excludeFromCoreTaste = false,
            steering = CultureSteeringOption.MORE_INTERNATIONAL,
            activeFrom = null,
            activeUntil = null,
            expiresAt = null,
            navidromePlaylistId = null,
            trackCount = 0,
            targetTracks = 25,
        ),
        ContextualMixUi(
            slug = "balanced",
            kind = "rolling",
            i18nKey = "mix.rolling.balanced",
            title = "Fresh Picks",
            subtitle = "Tuned to your recent momentum.",
            countryCode = "JP",
            localPct = 0,
            ownedPct = 50,
            offlinePriority = false,
            excludeFromCoreTaste = false,
            steering = CultureSteeringOption.BALANCED,
            activeFrom = null,
            activeUntil = null,
            expiresAt = "2026-12-13T00:00:00Z",
            navidromePlaylistId = "pl-bal-1",
            trackCount = 25,
            targetTracks = 25,
        ),
    )

    private fun sampleProfile(): UserCultureProfileUi = UserCultureProfileUi(
        homeCountry = "FR",
        preferredLanguages = listOf("fr", "en", "ja"),
        localCultureRatio = 0.625f,
        inferredAreaWeights = listOf("FR" to 0.55f, "GB" to 0.30f, "JP" to 0.15f),
        inferredLocalTags = listOf("french touch", "chanson", "electro"),
        weatherCity = "Lyon",
    )

    @Test
    fun roundTripsAllMixAndCultureProfileFieldsLosslessly() {
        val (store, file) = newStore()
        val mixes = sampleMixes()
        val profile = sampleProfile()

        store.saveMixes("https://soulbeet.example.com", "alice", mixes)
        store.saveCultureProfile("https://soulbeet.example.com", "alice", profile)

        assertTrue(file.isFile)
        val loaded = store.load("https://soulbeet.example.com", "alice")
        assertEquals(mixes, loaded.mixes)
        assertEquals(profile, loaded.cultureProfile)

        // Also verify nullable profile fields round-trip as null
        val minimalProfile = UserCultureProfileUi(
            homeCountry = null,
            preferredLanguages = emptyList(),
            localCultureRatio = 0.0f,
            inferredAreaWeights = emptyList(),
            inferredLocalTags = emptyList(),
            weatherCity = null,
        )
        store.saveCultureProfile("https://soulbeet.example.com", "alice", minimalProfile)
        val reloaded = store.load("https://soulbeet.example.com", "alice")
        assertEquals(mixes, reloaded.mixes)
        assertEquals(minimalProfile, reloaded.cultureProfile)
    }

    @Test
    fun partialSavesPreserveSiblingFieldsForSameAccount() {
        val (store, _) = newStore()
        val mixes = sampleMixes()
        val profile = sampleProfile()

        // Save only profile first
        store.saveCultureProfile("https://music.local", "doc", profile)
        val afterProfile = store.load("https://music.local", "doc")
        assertNull(afterProfile.mixes)
        assertEquals(profile, afterProfile.cultureProfile)

        // Saving mixes preserves profile
        store.saveMixes("https://music.local", "doc", mixes)
        val afterMixes = store.load("https://music.local", "doc")
        assertEquals(mixes, afterMixes.mixes)
        assertEquals(profile, afterMixes.cultureProfile)

        // Saving empty mixes list preserves profile and stores non-null empty list
        store.saveMixes("https://music.local", "doc", emptyList())
        val afterEmptyMixes = store.load("https://music.local", "doc")
        assertNotNull(afterEmptyMixes.mixes)
        assertTrue(afterEmptyMixes.mixes!!.isEmpty())
        assertEquals(profile, afterEmptyMixes.cultureProfile)
    }

    @Test
    fun accountScopingNormalizesUrlAndUsernameAndOverwritesOnAccountSwitch() {
        val (store, _) = newStore()
        val mixes = sampleMixes()
        val profile = sampleProfile()

        store.saveMixes("  https://music.example.com///  ", "  alice  ", mixes)
        store.saveCultureProfile("https://music.example.com", "alice", profile)

        // Normalized lookup hits cache
        val normalizedHit = store.load("https://music.example.com/", "alice")
        assertEquals(mixes, normalizedHit.mixes)
        assertEquals(profile, normalizedHit.cultureProfile)

        // Different username or server URL misses cache
        val wrongUser = store.load("https://music.example.com", "bob")
        assertNull(wrongUser.mixes)
        assertNull(wrongUser.cultureProfile)

        val wrongServer = store.load("https://other.example.com", "alice")
        assertNull(wrongServer.mixes)
        assertNull(wrongServer.cultureProfile)

        // Saving for a new account cleanly overwrites and does not retain old account's profile
        val bobMixes = listOf(mixes.first())
        store.saveMixes("https://music.example.com", "bob", bobMixes)

        val bobLoaded = store.load("https://music.example.com", "bob")
        assertEquals(bobMixes, bobLoaded.mixes)
        assertNull(bobLoaded.cultureProfile)

        val aliceAfterSwitch = store.load("https://music.example.com", "alice")
        assertNull(aliceAfterSwitch.mixes)
        assertNull(aliceAfterSwitch.cultureProfile)
    }

    @Test
    fun corruptAndInvalidJsonReturnsEmptySnapshotAndRecoversOnNextSave() {
        val (store, file) = newStore()

        // Missing file returns empty snapshot
        val missing = store.load("https://music.local", "alice")
        assertNull(missing.mixes)
        assertNull(missing.cultureProfile)

        // Truncated / malformed JSON
        file.writeText("{not valid json!!!", Charsets.UTF_8)
        val corrupt = store.load("https://music.local", "alice")
        assertNull(corrupt.mixes)
        assertNull(corrupt.cultureProfile)

        // Unknown schema version
        file.writeText("""{"version":999,"server_url":"https://music.local","username":"alice"}""", Charsets.UTF_8)
        val wrongVersion = store.load("https://music.local", "alice")
        assertNull(wrongVersion.mixes)
        assertNull(wrongVersion.cultureProfile)

        // Subsequent save overwrites corrupt file cleanly
        val profile = sampleProfile()
        store.saveCultureProfile("https://music.local", "alice", profile)
        val recovered = store.load("https://music.local", "alice")
        assertNull(recovered.mixes)
        assertEquals(profile, recovered.cultureProfile)
    }

    @Test
    fun clearDeletesCacheAndTempFiles() {
        val (store, file) = newStore()
        val tmpFile = File("${file.path}.tmp")

        store.saveMixes("https://music.local", "alice", sampleMixes())
        tmpFile.writeText("partial-write", Charsets.UTF_8)

        assertTrue(file.exists())
        assertTrue(tmpFile.exists())

        store.clear()

        assertFalse(file.exists())
        assertFalse(tmpFile.exists())
        val afterClear = store.load("https://music.local", "alice")
        assertNull(afterClear.mixes)
        assertNull(afterClear.cultureProfile)
    }

    @Test
    fun contextConstructorWritesIntoSoulbeetCoreDirectory() {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        val store = DiscoveryCacheStore(context)
        store.clear()

        val expectedFile = File(File(context.filesDir, "soulbeet_core"), "discovery_cache.json")
        store.saveMixes("https://music.local", "alice", sampleMixes())
        assertTrue(expectedFile.isFile)
        assertEquals(sampleMixes(), store.load("https://music.local", "alice").mixes)

        store.clear()
        assertFalse(expectedFile.exists())
    }

    @Test
    fun deserializationClampsRatioFiltersInvalidAreaWeightsAndSkipsBlankSlugMixes() {
        val (store, file) = newStore()

        // Ratio above 1.0 clamps to 1.0; invalid area weights and blank-slug mixes are dropped.
        file.writeText(
            """
            {
              "version": 1,
              "server_url": "https://music.local",
              "username": "alice",
              "mixes": [
                {"slug": "", "kind": "rolling", "title": "Empty Slug"},
                {"slug": "   ", "kind": "moment", "title": "Whitespace Slug"},
                {"slug": null, "kind": "seasonal", "title": "Null Slug"},
                {"kind": "rolling", "title": "Missing Slug"},
                {"slug": "balanced", "kind": "rolling", "title": "Fresh Picks", "track_count": 20, "target_tracks": 25}
              ],
              "culture_profile": {
                "home_country": "FR",
                "preferred_languages": ["fr"],
                "local_culture_ratio": 1.85,
                "inferred_area_weights": [
                  ["", 0.5],
                  ["   ", 0.4],
                  ["FR", 0.0],
                  ["DE", -0.25],
                  ["JP", 0.65]
                ],
                "inferred_local_tags": ["french touch"],
                "weather_city": "Lyon"
              }
            }
            """.trimIndent(),
            Charsets.UTF_8,
        )

        val highRatioLoaded = store.load("https://music.local", "alice")
        assertEquals(listOf("balanced"), highRatioLoaded.mixes?.map { it.slug })
        val highProfile = highRatioLoaded.cultureProfile
        assertNotNull(highProfile)
        assertEquals(1.0f, highProfile!!.localCultureRatio)
        assertEquals(listOf("JP" to 0.65f), highProfile.inferredAreaWeights)

        // Negative ratio clamps to 0.0.
        file.writeText(
            """
            {
              "version": 1,
              "server_url": "https://music.local",
              "username": "alice",
              "mixes": [],
              "culture_profile": {
                "home_country": null,
                "preferred_languages": [],
                "local_culture_ratio": -0.4,
                "inferred_area_weights": [],
                "inferred_local_tags": [],
                "weather_city": null
              }
            }
            """.trimIndent(),
            Charsets.UTF_8,
        )

        val lowRatioLoaded = store.load("https://music.local", "alice")
        assertNotNull(lowRatioLoaded.cultureProfile)
        assertEquals(0.0f, lowRatioLoaded.cultureProfile!!.localCultureRatio)
    }

    @Test
    fun `persists mix validity boundary and local clock metadata while reading legacy json`() {
        val (store, file) = newStore()
        val validUntil = 1_796_666_400_000L
        val mix = sampleMixes().first().copy(validUntilUnixMs = validUntil)

        store.saveMixes(
            serverUrl = "https://music.local",
            username = "alice",
            mixes = listOf(mix),
            validUntilUnixMs = validUntil,
            localHour = 17,
            localWeekday = 1,
            dateKey = "2026-12-07",
        )

        val loaded = store.load("https://music.local", "alice")
        assertEquals(validUntil, loaded.validUntilUnixMs)
        assertEquals(17, loaded.localHour)
        assertEquals(1, loaded.localWeekday)
        assertEquals("2026-12-07", loaded.dateKey)
        assertEquals(validUntil, loaded.mixes?.single()?.validUntilUnixMs)

        // Legacy payload without validity metadata still loads cleanly.
        file.writeText(
            """
            {
              "version": 1,
              "server_url": "https://music.local",
              "username": "alice",
              "mixes": [
                {"slug": "balanced", "kind": "rolling", "title": "Fresh Picks", "track_count": 20, "target_tracks": 25}
              ],
              "culture_profile": null
            }
            """.trimIndent(),
            Charsets.UTF_8,
        )
        val legacyLoaded = store.load("https://music.local", "alice")
        assertEquals(listOf("balanced"), legacyLoaded.mixes?.map { it.slug })
        assertNull(legacyLoaded.validUntilUnixMs)
        assertNull(legacyLoaded.localHour)
        assertNull(legacyLoaded.localWeekday)
        assertNull(legacyLoaded.dateKey)
        assertNull(legacyLoaded.mixes?.single()?.preparationState)
        assertNull(legacyLoaded.mixes?.single()?.preparationPhase)
        assertNull(legacyLoaded.mixes?.single()?.preparationCurrent)
        assertNull(legacyLoaded.mixes?.single()?.preparationTotal)
    }

    @Test
    fun stripsEphemeralPreparationFieldsOnSaveAndLoad() {
        val (store, file) = newStore()
        val preparingEmptyRolling = sampleMixes()[2].copy(
            trackCount = 0,
            preparationState = "preparing",
            preparationPhase = "Downloading",
            preparationCurrent = 6,
            preparationTotal = 15,
        )
        val preparingPopulatedRolling = sampleMixes()[2].copy(
            slug = "adventurous",
            trackCount = 12,
            preparationState = "preparing",
            preparationPhase = "Importing",
            preparationCurrent = 12,
            preparationTotal = 15,
        )
        val preparingEmptySeasonal = sampleMixes()[0].copy(
            trackCount = 0,
            preparationState = "preparing",
            preparationPhase = "SearchingSoulseek",
            preparationCurrent = 3,
            preparationTotal = 20,
        )

        store.saveMixes(
            "https://music.local",
            "alice",
            listOf(preparingEmptyRolling, preparingPopulatedRolling, preparingEmptySeasonal),
        )

        val loaded = store.load("https://music.local", "alice").mixes
        assertNotNull(loaded)
        assertEquals(3, loaded!!.size)

        // 0-track rolling mix downgrades to idle "pending" with no ephemeral phase/counters.
        assertEquals("pending", loaded[0].preparationState)
        assertNull(loaded[0].preparationPhase)
        assertNull(loaded[0].preparationCurrent)
        assertNull(loaded[0].preparationTotal)

        // Populated rolling mix and non-rolling seasonal mix strip all preparation fields.
        assertNull(loaded[1].preparationState)
        assertNull(loaded[1].preparationPhase)
        assertNull(loaded[1].preparationCurrent)
        assertNull(loaded[1].preparationTotal)

        assertNull(loaded[2].preparationState)
        assertNull(loaded[2].preparationPhase)
        assertNull(loaded[2].preparationCurrent)
        assertNull(loaded[2].preparationTotal)

        // Legacy cache JSON containing ephemeral fields is sanitized on load too.
        file.writeText(
            """
            {
              "version": 1,
              "server_url": "https://music.local",
              "username": "alice",
              "mixes": [
                {
                  "slug": "balanced",
                  "kind": "rolling",
                  "title": "Fresh Picks",
                  "track_count": 0,
                  "target_tracks": 15,
                  "preparation_state": "preparing",
                  "preparation_phase": "Downloading",
                  "preparation_current": 6,
                  "preparation_total": 15
                },
                {
                  "slug": "winter_holiday",
                  "kind": "seasonal",
                  "title": "Christmas Mix",
                  "track_count": 0,
                  "target_tracks": 20,
                  "preparation_state": "preparing",
                  "preparation_phase": "SearchingSoulseek",
                  "preparation_current": 2,
                  "preparation_total": 20
                }
              ],
              "culture_profile": null
            }
            """.trimIndent(),
            Charsets.UTF_8,
        )
        val sanitizedLegacy = store.load("https://music.local", "alice").mixes!!
        assertEquals("pending", sanitizedLegacy[0].preparationState)
        assertNull(sanitizedLegacy[0].preparationPhase)
        assertNull(sanitizedLegacy[0].preparationCurrent)
        assertNull(sanitizedLegacy[0].preparationTotal)

        assertNull(sanitizedLegacy[1].preparationState)
        assertNull(sanitizedLegacy[1].preparationPhase)
        assertNull(sanitizedLegacy[1].preparationCurrent)
        assertNull(sanitizedLegacy[1].preparationTotal)
    }
}
