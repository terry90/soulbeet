package org.soulbeet.media

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.net.Uri
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File
import java.security.MessageDigest
import kotlin.math.abs

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class AutoArtworkRendererTest {

    private lateinit var context: Context

    @Before
    fun setUp() {
        context = ApplicationProvider.getApplicationContext()
        AutoArtworkRenderer.clearLegacyCleanupStateForTests()
        File(context.cacheDir, AutoArtworkRenderer.CACHE_DIR_NAME).deleteRecursively()
    }

    @Test
    fun rendersAll34BuiltInMixSleevesAndAutoSlugsAsValid512x512ArgbPngs() {
        val builtInSlugs = listOf(
            // Weather (4)
            "rainy_day",
            "snow_day",
            "storm_night",
            "sunny_day",
            // Moments & Weekdays (8)
            "drive",
            "morning",
            "focus",
            "evening_unwind",
            "dinner_groove",
            "friday_night",
            "late_night",
            "sunday_morning",
            // Collection & Decades (5)
            "forgotten_gems",
            "fresh_arrivals",
            "decade_80s",
            "decade_90s",
            "decade_2000s",
            // Rolling (3)
            "comfort",
            "weekly_radar",
            "deep_cuts",
            // Curated (1)
            "curated_mix",
            // Seasonals (13)
            "winter_holiday",
            "new_years_eve",
            "cozy_winter",
            "lunar_new_year",
            "valentines",
            "carnival",
            "celtic_spring",
            "spring",
            "summer",
            "summer_solstice",
            "late_summer_reset",
            "autumn",
            "halloween",
            // Daily Mixes (9)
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
        assertEquals("Expected exact 43 built-in mix sleeves", 43, builtInSlugs.size)
        assertEquals(builtInSlugs.toSet(), AutoArtworkRenderer.BUILT_IN_MIX_SLUGS)

        val autoSlugs = listOf(
            "triage",
            "starred",
            "offline",
            "shuffle",
            "genre:jazz",
            "genre:R&B/Soul",
        )

        val aliases = listOf(
            "conservative" to "comfort",
            "balanced" to "weekly_radar",
            "adventurous" to "deep_cuts",
            "noel" to "winter_holiday",
            "christmas" to "winter_holiday",
            "nye" to "new_years_eve",
            "drive_mix" to "drive",
        )
        for ((alias, canonical) in aliases) {
            assertEquals("Alias $alias should normalize to $canonical", canonical, AutoArtworkRenderer.normalizeSlug(alias))
        }

        val decodeOpts = BitmapFactory.Options().apply {
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }

        for (slug in builtInSlugs + autoSlugs) {
            val file = AutoArtworkRenderer.renderOrGetCachedSleeve(context, slug)
            assertNotNull("Expected PNG file for slug '$slug'", file)
            assertTrue("Expected non-empty PNG for '$slug'", file!!.exists() && file.length() > 100L)
            assertEquals(
                "Expected cache dir ${AutoArtworkRenderer.CACHE_DIR_NAME} for '$slug'",
                AutoArtworkRenderer.CACHE_DIR_NAME,
                file.parentFile?.name,
            )

            // Verify valid PNG magic bytes
            val header = file.inputStream().use { input -> ByteArray(8).also { input.read(it) } }
            assertEquals(0x89.toByte(), header[0])
            assertEquals(0x50.toByte(), header[1])
            assertEquals(0x4E.toByte(), header[2])
            assertEquals(0x47.toByte(), header[3])

            val bmp = BitmapFactory.decodeFile(file.absolutePath, decodeOpts)
            assertNotNull("Expected decodable PNG for '$slug'", bmp)
            try {
                assertEquals("Width must be 512 for '$slug'", 512, bmp!!.width)
                assertEquals("Height must be 512 for '$slug'", 512, bmp.height)
                assertEquals("Config must be ARGB_8888 for '$slug'", Bitmap.Config.ARGB_8888, bmp.config)
            } finally {
                bmp?.recycle()
            }
        }
    }

    @Test
    fun redesignedAndSeasonalSleevesAreVisuallyDistinct() {
        val redesigned = listOf("new_years_eve", "cozy_winter", "valentines", "spring")
        val hashes = redesigned.associateWith { slug ->
            val file = AutoArtworkRenderer.renderOrGetCachedSleeve(context, slug)!!
            sha256Hex(file.readBytes())
        }
        assertEquals(
            "All 4 redesigned sleeves must produce unique rendered PNGs",
            redesigned.size,
            hashes.values.toSet().size,
        )

        // Ensure previously-aliased motifs no longer share identical shapes/outputs
        val pairsThatMustDiffer = listOf(
            "valentines" to "comfort",
            "spring" to "celtic_spring",
            "spring" to "comfort",
            "cozy_winter" to "snow_day",
            "cozy_winter" to "winter_holiday",
            "new_years_eve" to "triage",
            "new_years_eve" to "lunar_new_year",
            "dinner_groove" to "evening_unwind",
            "autumn" to "evening_unwind",
            "summer" to "sunny_day",
            "summer_solstice" to "summer",
            "halloween" to "late_night",
            "fresh_arrivals" to "triage",
            "forgotten_gems" to "deep_cuts",
        )
        for ((a, b) in pairsThatMustDiffer) {
            val fileA = AutoArtworkRenderer.renderOrGetCachedSleeve(context, a)!!
            val fileB = AutoArtworkRenderer.renderOrGetCachedSleeve(context, b)!!
            assertNotEquals(
                "Sleeves '$a' and '$b' must render visually distinct artwork",
                sha256Hex(fileA.readBytes()),
                sha256Hex(fileB.readBytes()),
            )
        }
    }

    private fun renderedTile(slug: String): Bitmap {
        val file = checkNotNull(AutoArtworkRenderer.renderOrGetCachedSleeve(context, slug))
        return checkNotNull(BitmapFactory.decodeFile(file.path))
    }

    @Test
    fun illustratedTilesUseTheSameCenterCropAsThePhone() {
        val slugs = listOf("mix.rolling.adventurous", "drive_mix", "rainy-day", "sunny_day", "late_night", "mix.moment.focus") +
            (1..6).map { "mix.taste_island.core.$it" }
        for (slug in slugs) {
            val source = BitmapFactory.decodeResource(context.resources, checkNotNull(mixIllustration(slug)))
            val scaled = Bitmap.createScaledBitmap(source, 768, 512, true)
            val expected = Bitmap.createBitmap(scaled, 128, 0, 512, 512)
            val tile = renderedTile(slug)
            try {
                for (y in 0 until 512) for (x in 0 until 512) {
                    val delta = rgbDelta(expected.getPixel(x, y), tile.getPixel(x, y))
                    if (delta > 3) throw AssertionError("$slug at ($x,$y) differs by $delta")
                }
            } finally {
                listOf(source, scaled, expected, tile).forEach { it.recycle() }
            }
        }
    }

    @Test
    fun noEdgeHuggingBorderAtOuterTwoPixelCorners() {
        val sampleSlugs = listOf(
            "weekly_radar",
            "comfort",
            "decade_80s",
            "valentines",
            "new_years_eve",
            "spring",
            "cozy_winter",
        )
        val cornerCoords = listOf(
            1 to 1,
            2 to 2,
            510 to 1,
            509 to 2,
            1 to 510,
            2 to 509,
            510 to 510,
            509 to 509,
            256 to 1,
            256 to 510,
            1 to 256,
            510 to 256,
        )
        for (slug in sampleSlugs) {
            val full = renderedTile(slug)
            val backdrop = AutoArtworkRenderer.renderBackdropOnlyBitmapForTests(slug)!!
            try {
                for ((x, y) in cornerCoords) {
                    val delta = rgbDelta(full.getPixel(x, y), backdrop.getPixel(x, y))
                    assertTrue(
                        "Outer 2px rim pixel ($x,$y) for '$slug' must not have an edge-hugging border (delta=$delta)",
                        delta <= 6,
                    )
                }
            } finally {
                full.recycle()
                backdrop.recycle()
            }
        }
    }

    @Test
    fun keyMotifsAreOpticallyCenteredNearTileCenter() {
        val keySlugs = listOf(
            "weekly_radar",
            "comfort",
            "decade_80s",
            "decade_90s",
            "decade_2000s",
            "valentines",
            "new_years_eve",
            "spring",
            "cozy_winter",
        )
        val center = 256.0
        val maxOffsetPx = 28.0 // Within ~5.5% of tile width from dead-center (256, 256)

        for (slug in keySlugs) {
            val full = renderedTile(slug)
            val backdrop = AutoArtworkRenderer.renderBackdropOnlyBitmapForTests(slug)!!
            try {
                var sumWeight = 0.0
                var sumX = 0.0
                var sumY = 0.0
                // Sample every 2px for crisp, fast foreground mass calculation
                var y = 0
                while (y < 512) {
                    var x = 0
                    while (x < 512) {
                        val delta = rgbDelta(full.getPixel(x, y), backdrop.getPixel(x, y))
                        if (delta >= 12) {
                            val weight = delta.toDouble()
                            sumWeight += weight
                            sumX += x * weight
                            sumY += y * weight
                        }
                        x += 2
                    }
                    y += 2
                }
                assertTrue("Expected visible foreground ink for '$slug'", sumWeight > 10_000.0)
                val cx = sumX / sumWeight
                val cy = sumY / sumWeight
                val dx = abs(cx - center)
                val dy = abs(cy - center)
                assertTrue(
                    "Motif '$slug' horizontal centroid ($cx) deviated by ${dx}px from 256 (max $maxOffsetPx)",
                    dx <= maxOffsetPx,
                )
                assertTrue(
                    "Motif '$slug' vertical centroid ($cy) deviated by ${dy}px from 256 (max $maxOffsetPx)",
                    dy <= maxOffsetPx,
                )
            } finally {
                full.recycle()
                backdrop.recycle()
            }
        }
    }

    @Test
    fun renderingRetiresOlderArtworkCaches() {
        val older = (1..4).map { version ->
            File(context.cacheDir, "auto_sleeves_v$version").apply {
                mkdirs()
                File(this, "sleeve_drive.png").writeBytes(byteArrayOf(1, 2, 3, 4))
            }
        }
        val rendered = AutoArtworkRenderer.renderOrGetCachedSleeve(context, "drive")
        assertNotNull(rendered)
        assertEquals("auto_sleeves_v5", rendered!!.parentFile?.name)
        older.forEach { assertFalse(it.exists()) }
    }

    @Test
    fun driveAndRadarHaveVisibleMarksInAllFourQuadrantsAt48Pixels() {
        for (slug in listOf("drive", "weekly_radar")) {
            val full = renderedTile(slug)
            val backdrop = AutoArtworkRenderer.renderBackdropOnlyBitmapForTests(slug)!!
            val tile = Bitmap.createScaledBitmap(full, 48, 48, true)
            val base = Bitmap.createScaledBitmap(backdrop, 48, 48, true)
            try {
                for (left in listOf(0, 24)) {
                    for (top in listOf(0, 24)) {
                        var visible = 0
                        for (x in left until left + 24) {
                            for (y in top until top + 24) {
                                if (rgbDelta(tile.getPixel(x, y), base.getPixel(x, y)) >= 120) visible++
                            }
                        }
                        assertTrue("$slug at ($left, $top) has only $visible distinct pixels", visible >= 12)
                    }
                }
            } finally {
                listOf(full, backdrop, tile, base).forEach { it.recycle() }
            }
        }
    }

    @Test
    fun sleeveUriIncludesVersionQueryAndParsesWithOrWithoutVersionAndLabel() {
        val authority = "org.soulbeet.app.art"

        val normalUri = CoverArtContentProvider.sleeveUriFor(authority, "spring")
        assertEquals(AutoArtworkRenderer.RENDER_VERSION.toString(), normalUri.getQueryParameter(CoverArtContentProvider.QUERY_VERSION))
        assertEquals("spring", CoverArtContentProvider.parseSleeveSlug(normalUri))

        val genreUri = CoverArtContentProvider.sleeveUriFor(authority, "genre:Jazz")
        assertEquals(AutoArtworkRenderer.RENDER_VERSION.toString(), genreUri.getQueryParameter(CoverArtContentProvider.QUERY_VERSION))
        assertEquals("Jazz", genreUri.getQueryParameter(CoverArtContentProvider.QUERY_LABEL))
        assertEquals("genre", CoverArtContentProvider.parseSleeveSlug(genreUri))

        val explicitLabelUri = CoverArtContentProvider.sleeveUriFor(authority, "genre", "Ambient")
        assertEquals(AutoArtworkRenderer.RENDER_VERSION.toString(), explicitLabelUri.getQueryParameter(CoverArtContentProvider.QUERY_VERSION))
        assertEquals("Ambient", explicitLabelUri.getQueryParameter(CoverArtContentProvider.QUERY_LABEL))
        assertEquals("genre", CoverArtContentProvider.parseSleeveSlug(explicitLabelUri))

        // Backward-compatible parsing without a version
        val unversioned = Uri.parse("content://$authority/sleeve/valentines")
        assertEquals("valentines", CoverArtContentProvider.parseSleeveSlug(unversioned))
        val unversionedGenre = Uri.parse("content://$authority/sleeve/genre?label=Soul")
        assertEquals("genre", CoverArtContentProvider.parseSleeveSlug(unversionedGenre))
        assertEquals("Soul", unversionedGenre.getQueryParameter(CoverArtContentProvider.QUERY_LABEL))
    }

    @Test
    fun tileUriIncludesVersionQueryAndParsesWithOrWithoutVersion() {
        val authority = "org.soulbeet.app.art"

        val seededTile = CoverArtContentProvider.tileUriFor(authority, "playlist", "Road Trip")
        assertEquals("playlist", CoverArtContentProvider.parseTileKind(seededTile))
        assertEquals("Road Trip", seededTile.getQueryParameter(CoverArtContentProvider.QUERY_FALLBACK_SEED))
        assertEquals(AutoArtworkRenderer.RENDER_VERSION.toString(), seededTile.getQueryParameter(CoverArtContentProvider.QUERY_VERSION))

        val blankSeedTile = CoverArtContentProvider.tileUriFor(authority, "album", "   ")
        assertEquals("album", CoverArtContentProvider.parseTileKind(blankSeedTile))
        assertEquals(AutoArtworkRenderer.RENDER_VERSION.toString(), blankSeedTile.getQueryParameter(CoverArtContentProvider.QUERY_VERSION))

        // Backward-compatible parsing for legacy unversioned tile URIs
        val legacySeeded = Uri.parse("content://$authority/tile/playlist?seed=Road%20Trip")
        assertEquals("playlist", CoverArtContentProvider.parseTileKind(legacySeeded))
        assertEquals("Road Trip", legacySeeded.getQueryParameter(CoverArtContentProvider.QUERY_FALLBACK_SEED))

        val legacyBare = Uri.parse("content://$authority/tile/artist")
        assertEquals("artist", CoverArtContentProvider.parseTileKind(legacyBare))
    }

    @Test
    fun dailyMixSleevesHaveDistinctNonFallbackPalettesAndCenteredArtwork() {
        val dailyMixSlugs = listOf(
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
        val fallbackPalette = AutoArtworkRenderer.resolvePaletteForTests("unknown_custom_mix_xyz")
        val fallbackFile = AutoArtworkRenderer.renderOrGetCachedSleeve(context, "unknown_custom_mix_xyz")!!
        val fallbackHash = sha256Hex(fallbackFile.readBytes())

        assertEquals(
            "mix.taste_island.core_1 should normalize to taste_island_core_1",
            "taste_island_core_1",
            AutoArtworkRenderer.normalizeSlug("mix.taste_island.core_1"),
        )

        val palettes = dailyMixSlugs.map { slug ->
            assertTrue("Slug '$slug' must be registered in BUILT_IN_MIX_SLUGS", slug in AutoArtworkRenderer.BUILT_IN_MIX_SLUGS)
            val palette = AutoArtworkRenderer.resolvePaletteForTests(slug)
            assertNotEquals("Slug '$slug' must not map to generic fallback palette", fallbackPalette, palette)
            assertNotEquals("Slug '$slug' must not use generic curated_mix fallback motif", "curated_mix", palette.motif)
            slug to palette
        }.toMap()

        assertEquals(
            "All 9 Daily Mix sleeves must have distinct palettes",
            dailyMixSlugs.size,
            palettes.values.toSet().size,
        )

        for (i in 1..6) {
            val slug = "taste_island_core_$i"
            assertEquals("0$i", palettes.getValue(slug).watermark)
            assertEquals("daily_mix_core", palettes.getValue(slug).motif)
        }
        assertEquals("daily_mix_musical", palettes.getValue("taste_island_specialty_musical").motif)
        assertEquals("daily_mix_holiday", palettes.getValue("taste_island_specialty_holiday").motif)
        assertEquals("daily_mix_kids", palettes.getValue("taste_island_specialty_kids").motif)

        val hashes = dailyMixSlugs.associateWith { slug ->
            val file = AutoArtworkRenderer.renderOrGetCachedSleeve(context, slug)!!
            val hash = sha256Hex(file.readBytes())
            assertNotEquals("Rendered PNG for '$slug' must differ from generic fallback", fallbackHash, hash)
            hash
        }
        assertEquals(
            "All 9 Daily Mix sleeves must render visually distinct PNGs",
            dailyMixSlugs.size,
            hashes.values.toSet().size,
        )

        // The six full-bleed illustrations are checked pixel-for-pixel above.
        val center = 256.0
        val maxOffsetPx = 28.0
        for (slug in dailyMixSlugs.filter { it.startsWith("taste_island_specialty_") }) {
            val full = renderedTile(slug)
            val backdrop = AutoArtworkRenderer.renderBackdropOnlyBitmapForTests(slug)!!
            try {
                var sumWeight = 0.0
                var sumX = 0.0
                var sumY = 0.0
                var y = 0
                while (y < 512) {
                    var x = 0
                    while (x < 512) {
                        val delta = rgbDelta(full.getPixel(x, y), backdrop.getPixel(x, y))
                        if (delta >= 12) {
                            val weight = delta.toDouble()
                            sumWeight += weight
                            sumX += x * weight
                            sumY += y * weight
                        }
                        x += 2
                    }
                    y += 2
                }
                assertTrue("Expected visible foreground ink for '$slug'", sumWeight > 10_000.0)
                val cx = sumX / sumWeight
                val cy = sumY / sumWeight
                assertTrue(
                    "Daily Mix '$slug' horizontal center ($cx) deviated too far from 256",
                    abs(cx - center) <= maxOffsetPx,
                )
                assertTrue(
                    "Daily Mix '$slug' vertical center ($cy) deviated too far from 256",
                    abs(cy - center) <= maxOffsetPx,
                )
            } finally {
                full.recycle()
                backdrop.recycle()
            }
        }
    }

    private fun rgbDelta(c1: Int, c2: Int): Int {
        val dr = abs(Color.red(c1) - Color.red(c2))
        val dg = abs(Color.green(c1) - Color.green(c2))
        val db = abs(Color.blue(c1) - Color.blue(c2))
        return dr + dg + db
    }

    private fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256")
            .digest(bytes)
            .joinToString("") { "%02x".format(it) }
}
