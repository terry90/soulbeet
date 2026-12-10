package org.soulbeet.media

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.DashPathEffect
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RadialGradient
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import java.io.File
import java.io.FileOutputStream
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.pow
import kotlin.math.sin

/**
 * Pure Android Canvas procedural renderer for Soulbeet's Midnight Studio artwork on Android Auto.
 *
 * Generates crisp 512x512 PNG files (disk-cached under `cacheDir/auto_sleeves_v2/`) with:
 * - Optical centering around (256, 256) inside a 12.5% safe-zone margin (`[64..448]`) so rounded
 *   and circular head-unit crops never clip core artwork.
 * - Bespoke Midnight Studio vector motifs for all 43 built-in mix sleeves (including Daily Mixes)
 *   plus Android Auto browse tiles (`triage`, `starred`, `offline`, `shuffle`, `mood:*`, `genre:*`,
 *   and fallbacks).
 * - Strict allowlisting and bounded cache keys so exported ContentProvider callers cannot fill
 *   disk space, plus striped synchronization and atomic temp-file renames so concurrent Binder
 *   threads never observe half-written PNGs.
 */
object AutoArtworkRenderer {

    const val RENDER_VERSION: Int = 2

    internal const val RENDER_SIZE_PX: Int = 512
    internal const val CACHE_DIR_NAME: String = "auto_sleeves_v$RENDER_VERSION"
    internal const val LEGACY_CACHE_DIR_NAME: String = "auto_sleeves_v1"

    private const val SAFE_INSET_FRAC: Float = 0.125f
    private const val LOCK_STRIPES: Int = 32

    private val renderLocks = Array(LOCK_STRIPES) { Any() }
    private val cleanedCacheRoots = ConcurrentHashMap.newKeySet<String>()

    private val ALLOWED_FALLBACK_KINDS = setOf("playlist", "album", "artist", "track")

    internal val BUILT_IN_MIX_SLUGS: Set<String> = setOf(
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
        // Daily Mixes (9: Core 1..6 + Specialty Musicals / Holiday / Kids)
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

    private val AUTO_BROWSE_SLUGS: Set<String> = setOf(
        "triage",
        "starred",
        "offline",
        "shuffle",
        "mood:upbeat",
        "mood:chill",
        "fallback",
    )

    private val KNOWN_SLEEVE_SLUGS: Set<String> = BUILT_IN_MIX_SLUGS + AUTO_BROWSE_SLUGS

    internal data class SleevePalette(
        val start: Int,
        val mid: Int,
        val end: Int,
        val midStop: Float,
        val accent: Int,
        val accentSoft: Int,
        val motif: String,
        val watermark: String? = null,
    )

    /**
     * Maps virtual `[0..200] x [0..200]` coordinates centered at `(100, 100)` into the centered
     * safe-zone `[inset .. sizePx - inset]` of the 512x512 square tile.
     */
    private class SquareViewBox(
        val sizePx: Float,
        insetFrac: Float = SAFE_INSET_FRAC,
    ) {
        val inset: Float = sizePx * insetFrac
        val span: Float = sizePx - 2f * inset
        val scale: Float = span / 200f

        fun x(vx: Float): Float = inset + vx * scale
        fun y(vy: Float): Float = inset + vy * scale
        fun s(v: Float): Float = v * scale
        fun rect(l: Float, t: Float, r: Float, b: Float): RectF = RectF(x(l), y(t), x(r), y(b))
        fun circleRect(cx: Float, cy: Float, r: Float): RectF =
            RectF(x(cx - r), y(cy - r), x(cx + r), y(cy + r))
    }

    fun renderOrGetCachedSleeve(
        context: Context,
        rawSlug: String,
        genreLabel: String? = null,
    ): File? {
        cleanupLegacyCacheOnce(context.cacheDir)
        val resolved = resolveSleeveRequest(rawSlug, genreLabel)
        return renderAndCacheSynchronized(context, resolved.safeKey, resolved.palette, resolved.slugForDraw)
    }

    fun renderOrGetCachedFallback(context: Context, kind: String, seed: String): File? {
        cleanupLegacyCacheOnce(context.cacheDir)
        val rawKind = kind.trim().lowercase(Locale.ROOT)
        val cleanKind = if (rawKind in ALLOWED_FALLBACK_KINDS) rawKind else "playlist"
        val cleanSeed = seed.trim().lowercase(Locale.ROOT).ifEmpty { cleanKind }
        val bucket = (cleanSeed.hashCode() and 0x7FFFFFFF) % FALLBACK_PALETTES.size
        val safeKey = "fallback_${cleanKind}_$bucket"
        val palette = FALLBACK_PALETTES[bucket].copy(motif = "fallback_$cleanKind")
        return renderAndCacheSynchronized(context, safeKey, palette, "$cleanKind:$bucket")
    }

    internal fun renderSleeveBitmapForTests(rawSlug: String, genreLabel: String? = null): Bitmap? {
        val resolved = resolveSleeveRequest(rawSlug, genreLabel)
        return renderSleeveBitmap(resolved.palette, resolved.slugForDraw)
    }

    internal fun renderBackdropOnlyBitmapForTests(rawSlug: String, genreLabel: String? = null): Bitmap? {
        val resolved = resolveSleeveRequest(rawSlug, genreLabel)
        return renderBackdropBitmap(resolved.palette)
    }

    internal fun resolvePaletteForTests(rawSlug: String, genreLabel: String? = null): SleevePalette =
        resolveSleeveRequest(rawSlug, genreLabel).palette

    internal fun clearLegacyCleanupStateForTests() {
        cleanedCacheRoots.clear()
    }

    private data class ResolvedSleeveRequest(
        val safeKey: String,
        val palette: SleevePalette,
        val slugForDraw: String,
    )

    private fun resolveSleeveRequest(rawSlug: String, genreLabel: String?): ResolvedSleeveRequest {
        val normalized = normalizeSlug(rawSlug)
        val isGenre = normalized == "genre" || normalized.startsWith("genre:")
        val effectiveGenre = if (isGenre) {
            (genreLabel ?: normalized.removePrefix("genre:")).trim()
        } else {
            null
        }

        // Strict cache-key bounding: unknown slugs map to one shared `sleeve_fallback.png`;
        // genres map to a bounded `(paletteIndex, 2-char alphanumeric monogram)` key.
        val (canonicalSlug, safeKey) = if (isGenre) {
            val cleanGenre = effectiveGenre.orEmpty()
            val paletteIdx = (cleanGenre.lowercase(Locale.ROOT).hashCode() and 0x7FFFFFFF) % GENRE_PALETTES.size
            val monogram = extractGenreMonogram(cleanGenre)
            "genre:$monogram" to "sleeve_genre_${paletteIdx}_${monogram.lowercase(Locale.ROOT)}"
        } else {
            val allowedSlug = if (normalized in KNOWN_SLEEVE_SLUGS) normalized else "fallback"
            allowedSlug to encodeFileKey("sleeve_$allowedSlug")
        }

        val palette = if (isGenre) {
            val paletteIdx = (effectiveGenre.orEmpty().lowercase(Locale.ROOT).hashCode() and 0x7FFFFFFF) % GENRE_PALETTES.size
            GENRE_PALETTES[paletteIdx]
        } else {
            paletteForSlug(canonicalSlug)
        }

        return ResolvedSleeveRequest(
            safeKey = safeKey,
            palette = palette,
            slugForDraw = canonicalSlug,
        )
    }

    private fun cleanupLegacyCacheOnce(cacheRoot: File?) {
        val root = cacheRoot ?: return
        val key = runCatching { root.canonicalPath }.getOrDefault(root.absolutePath)
        if (!cleanedCacheRoots.add(key)) return
        runCatching {
            val legacyDir = File(root, LEGACY_CACHE_DIR_NAME)
            if (legacyDir.exists()) {
                legacyDir.deleteRecursively()
            }
        }
    }

    private fun renderAndCacheSynchronized(
        context: Context,
        safeKey: String,
        palette: SleevePalette,
        slugForDraw: String,
    ): File? {
        val cacheDir = File(context.cacheDir, CACHE_DIR_NAME)
        val target = File(cacheDir, "$safeKey.png")
        if (target.exists() && target.isFile && target.length() > 0L) {
            return target
        }

        val stripe = renderLocks[(safeKey.hashCode() and 0x7FFFFFFF) % LOCK_STRIPES]
        return synchronized(stripe) {
            if (target.exists() && target.isFile && target.length() > 0L) {
                return@synchronized target
            }
            if (!cacheDir.exists()) {
                cacheDir.mkdirs()
            }
            val bitmap = renderSleeveBitmap(palette, slugForDraw) ?: return@synchronized null
            try {
                writePngAtomically(bitmap, target)
            } finally {
                bitmap.recycle()
            }
        }
    }

    internal fun normalizeSlug(raw: String): String {
        val lower = raw.trim().lowercase(Locale.ROOT)
        val stripped = when {
            lower.startsWith("mix.taste_island.") ->
                "taste_island_" + lower.removePrefix("mix.taste_island.").replace('.', '_')
            lower.startsWith("mix.seasonal.") -> lower.removePrefix("mix.seasonal.")
            lower.startsWith("mix.moment.") -> lower.removePrefix("mix.moment.")
            lower.startsWith("mix.rolling.") -> lower.removePrefix("mix.rolling.")
            lower.startsWith("mix.custom.") -> lower.removePrefix("mix.custom.")
            else -> lower
        }
        return when (val norm = stripped.replace('-', '_')) {
            "drive_mix" -> "drive"
            "balanced" -> "weekly_radar"
            "conservative" -> "comfort"
            "adventurous" -> "deep_cuts"
            "noel", "christmas" -> "winter_holiday"
            "nye" -> "new_years_eve"
            else -> norm.ifEmpty { "fallback" }
        }
    }

    private fun extractGenreMonogram(genre: String): String {
        val alnum = genre.filter { it.isLetterOrDigit() }.uppercase(Locale.ROOT)
        return alnum.take(2).ifEmpty { "FM" }
    }

    private fun renderBackdropBitmap(palette: SleevePalette): Bitmap? = runCatching {
        val size = RENDER_SIZE_PX
        val s = size.toFloat()
        val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        drawBackdrop(canvas, s, palette)
        bitmap
    }.getOrNull()

    private fun drawBackdrop(canvas: Canvas, s: Float, palette: SleevePalette) {
        // 1. Midnight Studio directional gradient backdrop
        val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            shader = LinearGradient(
                0f,
                0f,
                s,
                s,
                intArrayOf(palette.start, palette.mid, palette.end),
                floatArrayOf(0f, palette.midStop, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRect(0f, 0f, s, s, bgPaint)

        // 2. Optically centered ambient radial atmosphere
        val glowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            shader = RadialGradient(
                s * 0.50f,
                s * 0.48f,
                s * 0.58f,
                intArrayOf(
                    withAlpha(palette.accent, 0x3A),
                    withAlpha(palette.accentSoft, 0x16),
                    Color.TRANSPARENT,
                ),
                floatArrayOf(0f, 0.52f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRect(0f, 0f, s, s, glowPaint)

        // 3. Soft centered edge vignette (replaces hard 2px border so rounded/circular crops look native)
        val vignettePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            shader = RadialGradient(
                s * 0.50f,
                s * 0.50f,
                s * 0.72f,
                intArrayOf(Color.TRANSPARENT, Color.TRANSPARENT, 0x3C05020C),
                floatArrayOf(0f, 0.62f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRect(0f, 0f, s, s, vignettePaint)
    }

    private fun renderSleeveBitmap(palette: SleevePalette, slug: String): Bitmap? = runCatching {
        val size = RENDER_SIZE_PX
        val s = size.toFloat()
        val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        val vb = SquareViewBox(s, SAFE_INSET_FRAC)

        drawBackdrop(canvas, s, palette)
        drawMotif(canvas, vb, palette, slug)

        // Optically centered decade watermark via exact glyph bounding box
        palette.watermark?.let { mark ->
            val glowText = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = withAlpha(palette.accent, 0x36)
                textSize = s * 0.23f
                typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD)
                textAlign = Paint.Align.LEFT
                letterSpacing = -0.04f
                style = Paint.Style.STROKE
                strokeWidth = s * 0.014f
                strokeJoin = Paint.Join.ROUND
            }
            val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = withAlpha(palette.accent, 0xD8)
                textSize = s * 0.23f
                typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD)
                textAlign = Paint.Align.LEFT
                letterSpacing = -0.04f
            }
            drawOpticallyCenteredText(canvas, mark, s * 0.5f, s * 0.5f, glowText)
            drawOpticallyCenteredText(canvas, mark, s * 0.5f, s * 0.5f, textPaint)
        }

        bitmap
    }.getOrNull()

    private fun drawOpticallyCenteredText(
        canvas: Canvas,
        text: String,
        cx: Float,
        cy: Float,
        paint: Paint,
    ) {
        val bounds = Rect()
        paint.getTextBounds(text, 0, text.length, bounds)
        val drawX = cx - bounds.exactCenterX()
        val drawY = cy - bounds.exactCenterY()
        canvas.drawText(text, drawX, drawY, paint)
    }

    private fun strokePaint(color: Int, width: Float, dashed: FloatArray? = null): Paint =
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            this.color = color
            strokeWidth = width
            if (dashed != null) {
                pathEffect = DashPathEffect(dashed, 0f)
            }
        }

    private fun fillPaint(color: Int): Paint =
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            this.color = color
        }

    private fun drawRadialDisc(
        canvas: Canvas,
        cx: Float,
        cy: Float,
        r: Float,
        colors: IntArray,
        stops: FloatArray,
    ) {
        if (r <= 0f) return
        val p = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            shader = RadialGradient(cx, cy, r, colors, stops, Shader.TileMode.CLAMP)
        }
        canvas.drawCircle(cx, cy, r, p)
    }

    private fun drawMotif(canvas: Canvas, vb: SquareViewBox, p: SleevePalette, slug: String) {
        when (p.motif) {
            // --- Weather (4) ---
            "rainy_day" -> drawRainyDay(canvas, vb)
            "snow_day" -> drawSnowDay(canvas, vb)
            "storm_night" -> drawStormNight(canvas, vb)
            "sunny_day" -> drawSunnyDay(canvas, vb)

            // --- Moments & Weekdays (8) ---
            "drive" -> drawDrive(canvas, vb, p)
            "morning" -> drawMorning(canvas, vb)
            "focus" -> drawFocus(canvas, vb)
            "evening_unwind" -> drawEveningUnwind(canvas, vb)
            "dinner_groove" -> drawDinnerGroove(canvas, vb)
            "friday_night" -> drawFridayNight(canvas, vb)
            "late_night" -> drawLateNight(canvas, vb)
            "sunday_morning" -> drawSundayMorning(canvas, vb)

            // --- Collection & Decades (5) ---
            "forgotten_gems" -> drawForgottenGems(canvas, vb)
            "fresh_arrivals" -> drawFreshArrivals(canvas, vb)
            "decade_80s" -> drawDecade80s(canvas, vb, p)
            "decade_90s" -> drawDecade90s(canvas, vb, p)
            "decade_2000s" -> drawDecade2000s(canvas, vb, p)

            // --- Rolling (3) ---
            "comfort" -> drawComfort(canvas, vb, p)
            "weekly_radar" -> drawWeeklyRadar(canvas, vb)
            "deep_cuts" -> drawDeepCuts(canvas, vb)

            // --- Curated Mix (1) ---
            "curated_mix" -> drawCuratedMix(canvas, vb)

            // --- Seasonals (13) ---
            "winter_holiday" -> drawWinterHoliday(canvas, vb)
            "new_years_eve" -> drawNewYearsEve(canvas, vb)
            "cozy_winter" -> drawCozyWinter(canvas, vb)
            "lunar_new_year" -> drawLunarNewYear(canvas, vb)
            "valentines" -> drawValentines(canvas, vb)
            "carnival" -> drawCarnival(canvas, vb)
            "celtic_spring" -> drawCelticSpring(canvas, vb)
            "spring" -> drawSpring(canvas, vb)
            "summer" -> drawSummer(canvas, vb)
            "summer_solstice" -> drawSummerSolstice(canvas, vb)
            "late_summer_reset" -> drawLateSummerReset(canvas, vb)
            "autumn" -> drawAutumn(canvas, vb)
            "halloween" -> drawHalloween(canvas, vb)

            // --- Daily Mixes (9) ---
            "daily_mix_core" -> drawDailyMixCore(canvas, vb, p)
            "daily_mix_musical" -> drawDailyMixMusical(canvas, vb, p)
            "daily_mix_holiday" -> drawDailyMixHoliday(canvas, vb, p)
            "daily_mix_kids" -> drawDailyMixKids(canvas, vb, p)

            // --- Android Auto Browse Categories ---
            "triage" -> drawTriage(canvas, vb, p)
            "starred" -> drawStarred(canvas, vb, p)
            "offline" -> drawOffline(canvas, vb, p)
            "shuffle" -> drawShuffle(canvas, vb, p)
            "mood_upbeat" -> drawMoodUpbeat(canvas, vb, p)
            "mood_chill" -> drawMoodChill(canvas, vb, p)
            "genre" -> drawGenre(canvas, vb, p, slug)
            "fallback_artist" -> drawFallbackArtist(canvas, vb, p)
            "fallback_album", "fallback_track" -> drawFallbackVinyl(canvas, vb, p)
            else -> drawFallbackPlaylist(canvas, vb, p)
        }
    }

    // =========================================================================
    // Weather (4)
    // =========================================================================

    private fun drawRainyDay(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(92f),
            vb.s(82f),
            intArrayOf(0x3660A5FA, 0x1238BDF8, Color.TRANSPARENT),
            floatArrayOf(0f, 0.58f, 1f),
        )

        // Concentric puddle ripples centered at bottom of safe zone
        val rippleOuter = strokePaint(0x6293C5FD, vb.s(2.0f))
        val rippleInner = strokePaint(0x88BAE6FD.toInt(), vb.s(2.2f))
        canvas.drawOval(vb.rect(40f, 152f, 160f, 174f), rippleOuter)
        canvas.drawOval(vb.rect(68f, 158f, 132f, 170f), rippleInner)

        // Centered diagonal luminous rain streaks
        val streaks = arrayOf(
            floatArrayOf(64f, 34f, 44f, 92f, 2.2f, 0.72f),
            floatArrayOf(92f, 22f, 66f, 98f, 2.6f, 0.88f),
            floatArrayOf(122f, 26f, 96f, 102f, 2.8f, 0.92f),
            floatArrayOf(152f, 34f, 128f, 104f, 2.4f, 0.80f),
            floatArrayOf(168f, 66f, 146f, 126f, 2.0f, 0.65f),
            floatArrayOf(78f, 84f, 58f, 138f, 2.1f, 0.68f),
            floatArrayOf(114f, 86f, 94f, 144f, 2.4f, 0.82f),
            floatArrayOf(144f, 90f, 126f, 140f, 2.0f, 0.70f),
        )
        for (st in streaks) {
            val x1 = vb.x(st[0])
            val y1 = vb.y(st[1])
            val x2 = vb.x(st[2])
            val y2 = vb.y(st[3])
            val alpha = st[5]
            val paint = strokePaint(Color.WHITE, vb.s(st[4])).apply {
                shader = LinearGradient(
                    x1,
                    y1,
                    x2,
                    y2,
                    intArrayOf(
                        0x00BAE6FD,
                        withAlpha(0xFF93C5FD.toInt(), (0xB8 * alpha).toInt()),
                        withAlpha(0xFFE0F2FE.toInt(), (0xEC * alpha).toInt()),
                    ),
                    floatArrayOf(0f, 0.55f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawLine(x1, y1, x2, y2, paint)
        }
    }

    private fun drawSnowDay(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(100f),
            vb.s(84f),
            intArrayOf(0x38E0F2FE, 0x147DD3FC, Color.TRANSPARENT),
            floatArrayOf(0f, 0.55f, 1f),
        )
        // Hero ornate 6-arm Nordic snow crystal dead-center
        drawSnowCrystal(canvas, vb, 100f, 100f, 52f, 2.6f, 0xD8E0F2FE.toInt(), withChevrons = true)
        // Balanced satellite micro-crystals
        drawSnowCrystal(canvas, vb, 46f, 62f, 16f, 1.8f, 0x80BAE6FD.toInt(), withChevrons = false)
        drawSnowCrystal(canvas, vb, 154f, 138f, 16f, 1.8f, 0x80BAE6FD.toInt(), withChevrons = false)

        // Symmetric crystalline snow dust
        val dots = arrayOf(
            floatArrayOf(148f, 56f, 3.0f, 0.65f),
            floatArrayOf(52f, 144f, 3.0f, 0.65f),
            floatArrayOf(166f, 94f, 2.4f, 0.50f),
            floatArrayOf(34f, 106f, 2.4f, 0.50f),
            floatArrayOf(100f, 30f, 2.2f, 0.55f),
            floatArrayOf(100f, 170f, 2.2f, 0.55f),
        )
        for (d in dots) {
            canvas.drawCircle(
                vb.x(d[0]),
                vb.y(d[1]),
                vb.s(d[2]),
                fillPaint(withAlpha(0xFFF0F9FF.toInt(), (255 * d[3]).toInt())),
            )
        }
    }

    private fun drawSnowCrystal(
        canvas: Canvas,
        vb: SquareViewBox,
        cx: Float,
        cy: Float,
        r: Float,
        strokeW: Float,
        color: Int,
        withChevrons: Boolean,
    ) {
        val mainPaint = strokePaint(color, vb.s(strokeW))
        val branchPaint = strokePaint(withAlpha(color, (Color.alpha(color) * 0.78f).toInt()), vb.s(strokeW * 0.75f))
        for (i in 0 until 6) {
            val a = Math.toRadians(i * 60.0 - 90.0)
            val cosA = cos(a).toFloat()
            val sinA = sin(a).toFloat()
            canvas.drawLine(
                vb.x(cx),
                vb.y(cy),
                vb.x(cx + cosA * r),
                vb.y(cy + sinA * r),
                mainPaint,
            )
            if (withChevrons) {
                for (frac in floatArrayOf(0.52f, 0.76f)) {
                    val bx = cx + cosA * r * frac
                    val by = cy + sinA * r * frac
                    val bLen = r * if (frac < 0.6f) 0.24f else 0.16f
                    for (delta in doubleArrayOf(-45.0, 45.0)) {
                        val ba = Math.toRadians(i * 60.0 - 90.0 + delta)
                        canvas.drawLine(
                            vb.x(bx),
                            vb.y(by),
                            vb.x(bx + cos(ba).toFloat() * bLen),
                            vb.y(by + sin(ba).toFloat() * bLen),
                            branchPaint,
                        )
                    }
                }
            }
        }
        if (withChevrons) {
            val hex = Path()
            val hr = r * 0.28f
            for (i in 0 until 6) {
                val a = Math.toRadians(i * 60.0 - 90.0)
                val px = vb.x(cx + cos(a).toFloat() * hr)
                val py = vb.y(cy + sin(a).toFloat() * hr)
                if (i == 0) hex.moveTo(px, py) else hex.lineTo(px, py)
            }
            hex.close()
            canvas.drawPath(hex, branchPaint)
        }
        canvas.drawCircle(vb.x(cx), vb.y(cy), vb.s(r * 0.10f), fillPaint(color))
    }

    private fun drawStormNight(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(100f),
            vb.s(86f),
            intArrayOf(0x528B5CF6, 0x2238BDF8, Color.TRANSPARENT),
            floatArrayOf(0f, 0.50f, 1f),
        )
        // Subtle electric atmospheric ring framing the bolt
        canvas.drawCircle(vb.x(100f), vb.y(100f), vb.s(74f), strokePaint(0x2EA78BFA, vb.s(1.6f)))

        // Centered dramatic lightning bolt
        val bolt = Path().apply {
            moveTo(vb.x(118f), vb.y(24f))
            lineTo(vb.x(76f), vb.y(96f))
            lineTo(vb.x(112f), vb.y(96f))
            lineTo(vb.x(82f), vb.y(176f))
        }
        canvas.drawPath(bolt, strokePaint(0x28A78BFA, vb.s(18f)))
        canvas.drawPath(bolt, strokePaint(0x58C4B5FD, vb.s(8.5f)))
        val corePaint = strokePaint(Color.WHITE, vb.s(3.4f)).apply {
            shader = LinearGradient(
                vb.x(118f),
                vb.y(24f),
                vb.x(82f),
                vb.y(176f),
                intArrayOf(0x88E0E7FF.toInt(), 0xFFF5F3FF.toInt(), 0xDDC4B5FD.toInt(), 0x6638BDF8),
                floatArrayOf(0f, 0.25f, 0.72f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawPath(bolt, corePaint)

        // Subtle balanced electric sparks
        canvas.drawCircle(vb.x(60f), vb.y(66f), vb.s(2.4f), fillPaint(0x9938BDF8.toInt()))
        canvas.drawCircle(vb.x(140f), vb.y(134f), vb.s(2.4f), fillPaint(0x99C4B5FD.toInt()))
    }

    private fun drawSunnyDay(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(90f),
            intArrayOf(0x66FDE68A, 0x38FBBF24, 0x16FB923C, Color.TRANSPARENT),
            floatArrayOf(0f, 0.34f, 0.68f, 1f),
        )

        // 8 symmetric translucent golden sunbeam wedges
        val rayCount = 8
        for (i in 0 until rayCount) {
            val ang = (i * 2.0 * PI) / rayCount - PI / 2.0
            val halfSpread = 0.17
            val innerR = 30f
            val outerR = if (i % 2 == 0) 84f else 70f
            val poly = Path().apply {
                moveTo(vb.x(100f + cos(ang - halfSpread * 0.55).toFloat() * innerR), vb.y(100f + sin(ang - halfSpread * 0.55).toFloat() * innerR))
                lineTo(vb.x(100f + cos(ang - halfSpread).toFloat() * outerR), vb.y(100f + sin(ang - halfSpread).toFloat() * outerR))
                lineTo(vb.x(100f + cos(ang + halfSpread).toFloat() * outerR), vb.y(100f + sin(ang + halfSpread).toFloat() * outerR))
                lineTo(vb.x(100f + cos(ang + halfSpread * 0.55).toFloat() * innerR), vb.y(100f + sin(ang + halfSpread * 0.55).toFloat() * innerR))
                close()
            }
            val ex = vb.x(100f + cos(ang).toFloat() * outerR)
            val ey = vb.y(100f + sin(ang).toFloat() * outerR)
            val paint = fillPaint(Color.WHITE).apply {
                shader = LinearGradient(
                    cx,
                    cy,
                    ex,
                    ey,
                    intArrayOf(0x66FEF08A, 0x00FB923C),
                    floatArrayOf(0.15f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(poly, paint)
        }

        // Layered golden sun disc & halo ring
        canvas.drawCircle(cx, cy, vb.s(42f), strokePaint(0x48FDE68A, vb.s(1.6f)))
        canvas.drawCircle(cx, cy, vb.s(30f), fillPaint(0x48FEF08A))
        canvas.drawCircle(cx, cy, vb.s(20f), fillPaint(0xB8FDE68A.toInt()))
        canvas.drawCircle(cx, cy, vb.s(10f), fillPaint(0xEAFFFBEB.toInt()))
    }

    // =========================================================================
    // Moments & Weekdays (8)
    // =========================================================================

    private fun drawDrive(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val horizonVy = 98f
        val horizonY = vb.y(horizonVy)

        // Centered horizon glow
        drawRadialDisc(
            canvas,
            cx,
            horizonY,
            vb.s(82f),
            intArrayOf(withAlpha(p.accent, 0x52), 0x22FF00FF, Color.TRANSPARENT),
            floatArrayOf(0f, 0.52f, 1f),
        )

        // Clean inset concentric sunrise arcs strictly inside safe zone (max r = 74 -> y >= 24)
        for (i in 1..3) {
            val r = 24f + i * 16.5f
            val alpha = (0xA8 - i * 0x24).coerceAtLeast(0x36)
            val arcPaint = strokePaint(withAlpha(p.accent, alpha), vb.s(2.1f - i * 0.25f))
            canvas.drawArc(vb.circleRect(100f, horizonVy, r), 192f, 156f, false, arcPaint)
        }

        // Glowing half-sun resting on horizon
        val halfSun = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                0f,
                vb.y(horizonVy - 22f),
                0f,
                horizonY,
                intArrayOf(withAlpha(p.accent, 0x88), withAlpha(p.accentSoft, 0x22)),
                floatArrayOf(0f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawArc(vb.circleRect(100f, horizonVy, 22f), 180f, 180f, true, halfSun)

        // Crisp horizon line fading gracefully at both ends
        val horizonLine = strokePaint(Color.WHITE, vb.s(2.0f)).apply {
            shader = LinearGradient(
                vb.x(14f),
                horizonY,
                vb.x(186f),
                horizonY,
                intArrayOf(0x0033FFB0, withAlpha(p.accent, 0xA8), 0x0033FFB0),
                floatArrayOf(0f, 0.5f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawLine(vb.x(14f), horizonY, vb.x(186f), horizonY, horizonLine)

        // Symmetrical perspective highway rails & grid lanes terminating at vy = 178
        val bottomVy = 178f
        val lanePaint = strokePaint(withAlpha(p.accent, 0x44), vb.s(1.4f))
        canvas.drawLine(vb.x(84f), horizonY, vb.x(22f), vb.y(bottomVy), lanePaint)
        canvas.drawLine(vb.x(116f), horizonY, vb.x(178f), vb.y(bottomVy), lanePaint)

        val roadPaint = strokePaint(withAlpha(p.accent, 0xCC), vb.s(2.6f))
        canvas.drawLine(vb.x(92f), horizonY, vb.x(48f), vb.y(bottomVy), roadPaint)
        canvas.drawLine(vb.x(108f), horizonY, vb.x(152f), vb.y(bottomVy), roadPaint)

        // Horizontal perspective depth lines
        val gridYs = floatArrayOf(114f, 134f, 158f)
        for ((idx, gy) in gridYs.withIndex()) {
            val frac = (gy - horizonVy) / (bottomVy - horizonVy)
            val halfSpan = 22f + frac * 60f
            val gPaint = strokePaint(withAlpha(p.accentSoft, 0x52 - idx * 0x0E), vb.s(1.3f))
            canvas.drawLine(vb.x(100f - halfSpan), vb.y(gy), vb.x(100f + halfSpan), vb.y(gy), gPaint)
        }

        // Perspective dashed center highway line
        var vy = horizonVy + 8f
        var seg = 7f
        while (vy < bottomVy - 2f) {
            val yEnd = minOf(vy + seg, bottomVy)
            canvas.drawLine(cx, vb.y(vy), cx, vb.y(yEnd), roadPaint)
            vy = yEnd + seg * 0.72f
            seg *= 1.32f
        }

        // Luminous vanishing-point beacon
        canvas.drawCircle(cx, horizonY, vb.s(4.2f), fillPaint(withAlpha(p.accent, 0xF0)))
    }

    private fun drawMorning(canvas: Canvas, vb: SquareViewBox) {
        val horizonVy = 110f
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(horizonVy),
            vb.s(82f),
            intArrayOf(0x4CFB923C, 0x24FDA4AF, Color.TRANSPARENT),
            floatArrayOf(0f, 0.50f, 1f),
        )

        // Outer dawn halo arc
        canvas.drawArc(
            vb.circleRect(100f, horizonVy, 66f),
            180f,
            180f,
            false,
            strokePaint(0x6AFDA4AF, vb.s(1.8f)),
        )

        // Rising half-sun disc
        val sunPaint = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                0f,
                vb.y(horizonVy - 48f),
                0f,
                vb.y(horizonVy),
                intArrayOf(0xB8FDE68A.toInt(), 0x44FDA4AF),
                floatArrayOf(0f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawArc(vb.circleRect(100f, horizonVy, 48f), 180f, 180f, true, sunPaint)

        // Centered tapering reflection bars below horizon
        val bars = arrayOf(
            floatArrayOf(156f, 114f, 3.2f, 0.92f),
            floatArrayOf(122f, 128f, 2.8f, 0.74f),
            floatArrayOf(88f, 142f, 2.5f, 0.54f),
            floatArrayOf(54f, 156f, 2.2f, 0.36f),
        )
        for (b in bars) {
            val halfW = b[0] * 0.5f
            val x0 = vb.x(100f - halfW)
            val x1 = vb.x(100f + halfW)
            val y0 = vb.y(b[1])
            val h = vb.s(b[2])
            val op = b[3]
            val paint = fillPaint(Color.WHITE).apply {
                shader = LinearGradient(
                    x0,
                    y0,
                    x1,
                    y0,
                    intArrayOf(
                        0x00FDA4AF,
                        withAlpha(0xFFFED7AA.toInt(), (0xCC * op).toInt()),
                        0x00FDA4AF,
                    ),
                    floatArrayOf(0f, 0.5f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawRoundRect(RectF(x0, y0, x1, y0 + h), h / 2f, h / 2f, paint)
        }
    }

    private fun drawFocus(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(82f),
            intArrayOf(0x402DD4BF, 0x1638BDF8, Color.TRANSPARENT),
            floatArrayOf(0f, 0.55f, 1f),
        )

        // Symmetrical 4x4 outer calibration dots
        val coords = floatArrayOf(38f, 70f, 130f, 162f)
        val dotPaint = fillPaint(0x5A5EEAD4)
        for (vx in coords) {
            for (vy in coords) {
                if ((vx == 70f || vx == 130f) && (vy == 70f || vy == 130f)) continue
                canvas.drawCircle(vb.x(vx), vb.y(vy), vb.s(2.0f), dotPaint)
            }
        }

        // Precision concentric studio reticle
        canvas.drawCircle(cx, cy, vb.s(60f), strokePaint(0x665EEAD4, vb.s(2.0f)))
        canvas.drawCircle(cx, cy, vb.s(32f), strokePaint(0xA85EEAD4.toInt(), vb.s(2.4f)))

        // 4 cardinal calibration ticks
        val tickPaint = strokePaint(0xAA5EEAD4.toInt(), vb.s(2.2f))
        canvas.drawLine(cx, vb.y(24f), cx, vb.y(36f), tickPaint)
        canvas.drawLine(cx, vb.y(164f), cx, vb.y(176f), tickPaint)
        canvas.drawLine(vb.x(24f), cy, vb.x(36f), cy, tickPaint)
        canvas.drawLine(vb.x(164f), cy, vb.x(176f), cy, tickPaint)

        // Focal core
        canvas.drawCircle(cx, cy, vb.s(10f), fillPaint(0x2E5EEAD4))
        canvas.drawCircle(cx, cy, vb.s(5.5f), fillPaint(0xE85EEAD4.toInt()))
    }

    private fun drawEveningUnwind(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(96f),
            vb.s(84f),
            intArrayOf(0x46F97316, 0x1EE879F9, Color.TRANSPARENT),
            floatArrayOf(0f, 0.50f, 1f),
        )

        // Centered twilight crescent moon via Path.Op.DIFFERENCE
        val outer = Path().apply { addCircle(vb.x(98f), vb.y(82f), vb.s(36f), Path.Direction.CW) }
        val cutout = Path().apply { addCircle(vb.x(113f), vb.y(70f), vb.s(31f), Path.Direction.CW) }
        outer.op(cutout, Path.Op.DIFFERENCE)
        canvas.drawPath(outer, fillPaint(0x9EFED7AA.toInt()))
        canvas.drawPath(outer, strokePaint(0xD8FED7AA.toInt(), vb.s(1.6f)))

        // Balanced evening star & dusk constellation dots
        canvas.drawPath(buildSharpFourPointStar(vb.x(146f), vb.y(66f), vb.s(9.5f), vb.s(2.8f)), fillPaint(0xC2FDE68A.toInt()))
        canvas.drawCircle(vb.x(52f), vb.y(60f), vb.s(2.4f), fillPaint(0x98FDE68A.toInt()))
        canvas.drawCircle(vb.x(150f), vb.y(104f), vb.s(2.0f), fillPaint(0x78FDE68A))
        canvas.drawCircle(vb.x(58f), vb.y(110f), vb.s(1.8f), fillPaint(0x70FDBA74))

        // 3 serene sunset shimmer bands centered below moon
        val bands = arrayOf(
            floatArrayOf(152f, 138f, 3.0f, 1.0f),
            floatArrayOf(118f, 152f, 2.6f, 0.72f),
            floatArrayOf(82f, 166f, 2.2f, 0.48f),
        )
        for (b in bands) {
            val hw = b[0] * 0.5f
            val x0 = vb.x(100f - hw)
            val x1 = vb.x(100f + hw)
            val y0 = vb.y(b[1])
            val h = vb.s(b[2])
            val paint = fillPaint(Color.WHITE).apply {
                shader = LinearGradient(
                    x0,
                    y0,
                    x1,
                    y0,
                    intArrayOf(
                        0x00FDBA74,
                        withAlpha(0xFFFDBA74.toInt(), (0xAA * b[3]).toInt()),
                        withAlpha(0xFFF472B6.toInt(), (0x44 * b[3]).toInt()),
                        0x00F472B6,
                    ),
                    floatArrayOf(0f, 0.42f, 0.74f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawRoundRect(RectF(x0, y0, x1, y0 + h), h / 2f, h / 2f, paint)
        }
    }

    private fun drawDinnerGroove(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(108f),
            vb.s(84f),
            intArrayOf(0x4CF59E0B, 0x20FB7185, Color.TRANSPARENT),
            floatArrayOf(0f, 0.54f, 1f),
        )

        // 5 symmetrical candlelit studio pillars grounded at y = 160
        // (cx, topY, width, isWarm, opacity)
        val pillars = arrayOf(
            floatArrayOf(46f, 94f, 14f, 0f, 0.85f),
            floatArrayOf(73f, 64f, 16f, 1f, 1.0f),
            floatArrayOf(100f, 48f, 18f, 1f, 1.0f),
            floatArrayOf(127f, 68f, 16f, 0f, 0.95f),
            floatArrayOf(154f, 98f, 14f, 0f, 0.80f),
        )
        val baseY = 160f
        for (pl in pillars) {
            val cx = pl[0]
            val topY = pl[1]
            val w = pl[2]
            val isWarm = pl[3] > 0.5f
            val op = pl[4]
            val rect = vb.rect(cx - w / 2f, topY, cx + w / 2f, baseY)
            val paint = fillPaint(Color.WHITE).apply {
                shader = LinearGradient(
                    0f,
                    rect.top,
                    0f,
                    rect.bottom,
                    if (isWarm) {
                        intArrayOf(
                            0x00FBBF24,
                            withAlpha(0xFFFBBF24.toInt(), (0x5A * op).toInt()),
                            withAlpha(0xFFFDE68A.toInt(), (0xCC * op).toInt()),
                            withAlpha(0xFFFB923C.toInt(), (0x38 * op).toInt()),
                        )
                    } else {
                        intArrayOf(
                            0x00FDA4AF,
                            withAlpha(0xFFFDA4AF.toInt(), (0x50 * op).toInt()),
                            withAlpha(0xFFFBBF24.toInt(), (0xA8 * op).toInt()),
                            withAlpha(0xFFF59E0B.toInt(), (0x28 * op).toInt()),
                        )
                    },
                    floatArrayOf(0f, 0.24f, 0.72f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            val r = vb.s(w * 0.5f)
            canvas.drawRoundRect(rect, r, r, paint)
        }

        // Glowing candle flame drops floating above center 3 pillars
        canvas.drawCircle(vb.x(73f), vb.y(82f), vb.s(3.4f), fillPaint(0xD8FEF3C7.toInt()))
        canvas.drawCircle(vb.x(100f), vb.y(66f), vb.s(4.2f), fillPaint(0xF0FFFBEB.toInt()))
        canvas.drawCircle(vb.x(127f), vb.y(86f), vb.s(3.0f), fillPaint(0xC8FDE68A.toInt()))

        // Warm table horizon line
        val tablePaint = strokePaint(Color.WHITE, vb.s(2.0f)).apply {
            shader = LinearGradient(
                vb.x(26f),
                vb.y(162f),
                vb.x(174f),
                vb.y(162f),
                intArrayOf(0x00FBBF24, 0x8CFBBF24.toInt(), 0x00FBBF24),
                floatArrayOf(0f, 0.5f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawLine(vb.x(26f), vb.y(162f), vb.x(174f), vb.y(162f), tablePaint)
    }

    private fun drawFridayNight(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(100f),
            vb.s(86f),
            intArrayOf(0x52F472F4, 0x1E38BDF8, Color.TRANSPARENT),
            floatArrayOf(0f, 0.52f, 1f),
        )
        // Subtle club orbit halo
        canvas.drawCircle(vb.x(100f), vb.y(100f), vb.s(68f), strokePaint(0x2EF472F4, vb.s(1.4f)))

        // Centered constellation of vibrant 4-point neon starlight flares
        val stars = arrayOf(
            Triple(100f to 96f, 28f to 6.5f, 0xE8F5D0FE.toInt()),
            Triple(54f to 132f, 16f to 4.0f, 0xCC33FFB0.toInt()),
            Triple(148f to 134f, 15f to 3.8f, 0xCCF472F4.toInt()),
            Triple(62f to 58f, 12f to 3.0f, 0xC07DD3FC.toInt()),
            Triple(142f to 56f, 11f to 2.8f, 0xC8F5D0FE.toInt()),
        )
        for ((pos, radii, color) in stars) {
            val sx = vb.x(pos.first)
            val sy = vb.y(pos.second)
            drawRadialDisc(
                canvas,
                sx,
                sy,
                vb.s(radii.first * 1.15f),
                intArrayOf(withAlpha(color, 0x44), Color.TRANSPARENT),
                floatArrayOf(0f, 1f),
            )
            canvas.drawPath(
                buildSharpFourPointStar(sx, sy, vb.s(radii.first), vb.s(radii.second)),
                fillPaint(color),
            )
        }

        // Crisp sparkle accents
        canvas.drawCircle(vb.x(100f), vb.y(152f), vb.s(2.4f), fillPaint(0xB8F5D0FE.toInt()))
        canvas.drawCircle(vb.x(100f), vb.y(42f), vb.s(2.2f), fillPaint(0xAAFFFFFF.toInt()))
        canvas.drawCircle(vb.x(38f), vb.y(96f), vb.s(2.0f), fillPaint(0x99F472F4.toInt()))
        canvas.drawCircle(vb.x(162f), vb.y(96f), vb.s(2.0f), fillPaint(0x9933FFB0.toInt()))
    }

    private fun drawLateNight(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(100f),
            vb.s(84f),
            intArrayOf(0x4AA855F7, 0x1E38BDF8, Color.TRANSPARENT),
            floatArrayOf(0f, 0.52f, 1f),
        )

        // Centered baseline
        val baseY = vb.y(100f)
        canvas.drawLine(vb.x(18f), baseY, vb.x(182f), baseY, strokePaint(0x3CD8B4FE, vb.s(1.4f)))

        // Twin interwoven smooth midnight synthwave oscilloscope curves
        val primaryWave = Path().apply {
            moveTo(vb.x(16f), vb.y(100f))
            cubicTo(vb.x(48f), vb.y(46f), vb.x(76f), vb.y(152f), vb.x(106f), vb.y(94f))
            cubicTo(vb.x(132f), vb.y(48f), vb.x(158f), vb.y(124f), vb.x(184f), vb.y(96f))
        }
        val secondaryWave = Path().apply {
            moveTo(vb.x(20f), vb.y(112f))
            cubicTo(vb.x(54f), vb.y(72f), vb.x(84f), vb.y(158f), vb.x(116f), vb.y(108f))
            cubicTo(vb.x(142f), vb.y(74f), vb.x(164f), vb.y(116f), vb.x(182f), vb.y(104f))
        }

        // Wide ambient violet halo
        canvas.drawPath(primaryWave, strokePaint(0x30C084FC, vb.s(12f)))

        val primaryPaint = strokePaint(Color.WHITE, vb.s(3.0f)).apply {
            shader = LinearGradient(
                vb.x(16f),
                0f,
                vb.x(184f),
                0f,
                intArrayOf(0x00C084FC, 0xE0D8B4FE.toInt(), 0xD07DD3FC.toInt(), 0x0038BDF8),
                floatArrayOf(0f, 0.28f, 0.72f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        val secondaryPaint = strokePaint(Color.WHITE, vb.s(1.8f)).apply {
            shader = LinearGradient(
                vb.x(20f),
                0f,
                vb.x(182f),
                0f,
                intArrayOf(0x00C084FC, 0x7AD8B4FE, 0x6C7DD3FC, 0x0038BDF8),
                floatArrayOf(0f, 0.30f, 0.72f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawPath(primaryWave, primaryPaint)
        canvas.drawPath(secondaryWave, secondaryPaint)

        // Midnight dust stars
        canvas.drawCircle(vb.x(64f), vb.y(46f), vb.s(2.4f), fillPaint(0xB8E9D5FF.toInt()))
        canvas.drawCircle(vb.x(138f), vb.y(42f), vb.s(2.8f), fillPaint(0xC8BAE6FD.toInt()))
        canvas.drawCircle(vb.x(150f), vb.y(148f), vb.s(2.2f), fillPaint(0x98D8B4FE.toInt()))
        canvas.drawCircle(vb.x(52f), vb.y(148f), vb.s(2.0f), fillPaint(0x88C084FC.toInt()))
    }

    private fun drawSundayMorning(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(86f),
            intArrayOf(0x4AF59E0B, 0x20FED7AA, Color.TRANSPARENT),
            floatArrayOf(0f, 0.54f, 1f),
        )

        // Frame diagonal morning sunbeams inside a clean centered circular window
        val windowR = vb.s(76f)
        val clipCircle = Path().apply { addCircle(cx, cy, windowR, Path.Direction.CW) }
        canvas.save()
        canvas.clipPath(clipCircle)

        val slats = arrayOf(
            floatArrayOf(44f, 20f, 66f, 20f, 20f, 180f, -2f, 180f, 0.52f),
            floatArrayOf(82f, 20f, 108f, 20f, 60f, 180f, 34f, 180f, 0.85f),
            floatArrayOf(122f, 20f, 146f, 20f, 98f, 180f, 74f, 180f, 0.72f),
            floatArrayOf(160f, 20f, 184f, 20f, 138f, 180f, 114f, 180f, 0.56f),
        )
        for (sl in slats) {
            val poly = Path().apply {
                moveTo(vb.x(sl[0]), vb.y(sl[1]))
                lineTo(vb.x(sl[2]), vb.y(sl[3]))
                lineTo(vb.x(sl[4]), vb.y(sl[5]))
                lineTo(vb.x(sl[6]), vb.y(sl[7]))
                close()
            }
            val op = sl[8]
            val paint = fillPaint(Color.WHITE).apply {
                shader = LinearGradient(
                    vb.x(sl[2]),
                    vb.y(sl[1]),
                    vb.x(sl[6]),
                    vb.y(sl[7]),
                    intArrayOf(
                        withAlpha(0xFFFEF3C7.toInt(), (0x88 * op).toInt()),
                        withAlpha(0xFFFDBA74.toInt(), (0x48 * op).toInt()),
                        0x00FDBA74,
                    ),
                    floatArrayOf(0f, 0.55f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(poly, paint)
        }
        canvas.restore()

        // Delicate warm window rim
        canvas.drawCircle(cx, cy, windowR, strokePaint(0x4CFED7AA, vb.s(1.6f)))

        // Warm dust motes drifting inside the sunbeams
        canvas.drawCircle(vb.x(88f), vb.y(72f), vb.s(2.8f), fillPaint(0xD8FEF3C7.toInt()))
        canvas.drawCircle(vb.x(122f), vb.y(104f), vb.s(2.2f), fillPaint(0xB8FED7AA.toInt()))
        canvas.drawCircle(vb.x(76f), vb.y(128f), vb.s(2.0f), fillPaint(0xA4FDE68A.toInt()))
        canvas.drawCircle(vb.x(118f), vb.y(64f), vb.s(1.8f), fillPaint(0x98FEF3C7.toInt()))
    }

    // =========================================================================
    // Collection & Decades (5)
    // =========================================================================

    private fun drawForgottenGems(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(86f),
            intArrayOf(0x42FFD166, 0x16FBBF24, Color.TRANSPARENT),
            floatArrayOf(0f, 0.56f, 1f),
        )

        // Subtle golden vinyl disc base + diagonal specular sheen
        canvas.drawCircle(cx, cy, vb.s(78f), fillPaint(0x1AFFD166))
        val sheenPaint = fillPaint(0x1EFEF08A)
        canvas.drawArc(vb.circleRect(100f, 100f, 78f), -58f, 34f, true, sheenPaint)
        canvas.drawArc(vb.circleRect(100f, 100f, 78f), 122f, 34f, true, sheenPaint)

        // Concentric archival gold grooves
        val grooves = arrayOf(
            floatArrayOf(34f, 0.68f, 1.9f),
            floatArrayOf(46f, 0.56f, 1.7f),
            floatArrayOf(58f, 0.44f, 1.5f),
            floatArrayOf(68f, 0.34f, 1.4f),
            floatArrayOf(78f, 0.48f, 2.0f),
        )
        for (g in grooves) {
            canvas.drawCircle(
                cx,
                cy,
                vb.s(g[0]),
                strokePaint(withAlpha(0xFFFFD166.toInt(), (255 * g[1]).toInt()), vb.s(g[2])),
            )
        }

        // Gold center label & spindle hole
        canvas.drawCircle(cx, cy, vb.s(22f), fillPaint(0x52FFD166))
        canvas.drawCircle(cx, cy, vb.s(22f), strokePaint(0xB8FFD166.toInt(), vb.s(2.0f)))
        canvas.drawCircle(cx, cy, vb.s(6.5f), fillPaint(0xFF1C1028.toInt()))
        canvas.drawCircle(cx, cy, vb.s(6.5f), strokePaint(0x88FFD166.toInt(), vb.s(1.2f)))
    }

    private fun drawFreshArrivals(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(100f),
            vb.s(84f),
            intArrayOf(0x4400FF9D, 0x146EE7B7, Color.TRANSPARENT),
            floatArrayOf(0f, 0.56f, 1f),
        )

        // Centered 11-bar symmetrical fresh mint audio waveform
        val heights = floatArrayOf(26f, 52f, 32f, 78f, 54f, 106f, 64f, 84f, 44f, 58f, 28f)
        val barW = 7.5f
        val gap = 6.5f
        val totalW = heights.size * barW + (heights.size - 1) * gap
        var vx = 100f - totalW / 2f

        for ((idx, h) in heights.withIndex()) {
            val top = 100f - h / 2f
            val rect = vb.rect(vx, top, vx + barW, top + h)
            val isPeak = idx == 3 || idx == 5 || idx == 7
            val paint = fillPaint(Color.WHITE).apply {
                shader = LinearGradient(
                    0f,
                    rect.top,
                    0f,
                    rect.bottom,
                    intArrayOf(
                        if (isPeak) 0xF06EE7B7.toInt() else 0xB833FFB0.toInt(),
                        if (isPeak) 0xCC33FFB0.toInt() else 0x7A33FFB0,
                    ),
                    floatArrayOf(0f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            val cr = vb.s(barW / 2f)
            canvas.drawRoundRect(rect, cr, cr, paint)
            vx += barW + gap
        }
    }

    private fun drawDecade80s(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        val outerR = vb.s(82f) // 82 * 1.92 = 157.4px (~0.31f * 512, well under 0.37f * s)

        // Clipped synthwave neon magenta-to-cyan wash + horizon scanlines inside outer ring
        val clip = Path().apply { addCircle(cx, cy, outerR, Path.Direction.CW) }
        canvas.save()
        canvas.clipPath(clip)
        val wash = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                cx - outerR,
                cy - outerR,
                cx + outerR,
                cy + outerR,
                intArrayOf(0x38FF00FF, 0x2622D3EE),
                floatArrayOf(0f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawCircle(cx, cy, outerR, wash)
        val scanPaint = strokePaint(0x5222D3EE, vb.s(1.6f))
        for (vy in floatArrayOf(140f, 152f, 164f)) {
            canvas.drawLine(vb.x(22f), vb.y(vy), vb.x(178f), vb.y(vy), scanPaint)
        }
        canvas.restore()

        // Concentric framing rings
        canvas.drawCircle(cx, cy, outerR, strokePaint(withAlpha(p.accent, 0x62), vb.s(2.0f)))
        canvas.drawCircle(cx, cy, vb.s(66f), strokePaint(0x4A22D3EE, vb.s(1.4f)))
    }

    private fun drawDecade90s(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        val outerR = vb.s(82f)

        // Centered rose-coral halftone dot matrix inside outer ring
        val dotPaint = fillPaint(0x3EFDA4AF)
        val step = 14f
        var vx = 30f
        while (vx <= 170f) {
            var vy = 30f
            while (vy <= 170f) {
                val dx = vx - 100f
                val dy = vy - 100f
                if (dx * dx + dy * dy <= 76f * 76f) {
                    canvas.drawCircle(vb.x(vx), vb.y(vy), vb.s(1.7f), dotPaint)
                }
                vy += step
            }
            vx += step
        }

        canvas.drawCircle(cx, cy, outerR, strokePaint(withAlpha(p.accent, 0x64), vb.s(2.0f)))
        canvas.drawCircle(cx, cy, vb.s(66f), strokePaint(withAlpha(p.accentSoft, 0x46), vb.s(1.5f), floatArrayOf(vb.s(8f), vb.s(6f))))
    }

    private fun drawDecade2000s(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        val outerR = vb.s(82f)

        // Clipped Y2K sky-blue/violet prismatic diagonal facets inside outer ring
        val clip = Path().apply { addCircle(cx, cy, outerR, Path.Direction.CW) }
        canvas.save()
        canvas.clipPath(clip)
        val prismA = Path().apply {
            moveTo(vb.x(18f), vb.y(18f))
            lineTo(vb.x(182f), vb.y(18f))
            lineTo(vb.x(182f), vb.y(182f))
            close()
        }
        val prismPaint = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                vb.x(18f),
                vb.y(18f),
                vb.x(182f),
                vb.y(182f),
                intArrayOf(0x4638BDF8, 0x26C084FC, Color.TRANSPARENT),
                floatArrayOf(0f, 0.54f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawPath(prismA, prismPaint)
        canvas.restore()

        canvas.drawCircle(cx, cy, outerR, strokePaint(withAlpha(p.accent, 0x68), vb.s(2.0f)))
        canvas.drawCircle(cx, cy, vb.s(66f), strokePaint(withAlpha(p.accentSoft, 0x48), vb.s(1.4f)))
    }

    // =========================================================================
    // Rolling (3)
    // =========================================================================

    private fun drawComfort(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(0x4233FFB0, 0x125EEAD4, Color.TRANSPARENT),
            floatArrayOf(0f, 0.58f, 1f),
        )

        // Strictly centered concentric halo rings (no downward droop)
        canvas.drawCircle(cx, cy, vb.s(74f), strokePaint(withAlpha(p.accent, 0x36), vb.s(1.6f)))
        canvas.drawCircle(cx, cy, vb.s(46f), strokePaint(withAlpha(p.accent, 0x5A), vb.s(2.0f)))

        // 3 symmetrical smooth harmonic resonance wave ribbons crossing dead-center
        val waveOffsets = floatArrayOf(-20f, 0f, 20f)
        val waveAlphas = intArrayOf(0x78, 0xD0, 0x78)
        val waveWidths = floatArrayOf(2.0f, 2.8f, 2.0f)
        for (i in waveOffsets.indices) {
            val baseY = 100f + waveOffsets[i]
            val path = Path().apply {
                moveTo(vb.x(20f), vb.y(baseY))
                quadTo(vb.x(60f), vb.y(baseY - 26f), vb.x(100f), vb.y(baseY))
                quadTo(vb.x(140f), vb.y(baseY + 26f), vb.x(180f), vb.y(baseY))
            }
            val paint = strokePaint(Color.WHITE, vb.s(waveWidths[i])).apply {
                shader = LinearGradient(
                    vb.x(20f),
                    0f,
                    vb.x(180f),
                    0f,
                    intArrayOf(
                        0x0033FFB0,
                        withAlpha(p.accent, waveAlphas[i]),
                        withAlpha(p.accent, waveAlphas[i]),
                        0x0033FFB0,
                    ),
                    floatArrayOf(0f, 0.22f, 0.78f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(path, paint)
        }

        // Luminous warm mint center core
        canvas.drawCircle(cx, cy, vb.s(12f), fillPaint(0x3833FFB0))
        canvas.drawCircle(cx, cy, vb.s(5.5f), fillPaint(0xE833FFB0.toInt()))
    }

    private fun drawWeeklyRadar(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(86f),
            intArrayOf(0x40F472F4, 0x1C33FFB0, Color.TRANSPARENT),
            floatArrayOf(0f, 0.56f, 1f),
        )

        // Luminous discovery sweep wedge
        canvas.drawArc(
            vb.circleRect(100f, 100f, 74f),
            -46f,
            48f,
            true,
            fillPaint(0x2833FFB0),
        )

        // Subtle crosshairs
        val axisPaint = strokePaint(0x2CF472F4, vb.s(1.2f))
        canvas.drawLine(vb.x(22f), cy, vb.x(178f), cy, axisPaint)
        canvas.drawLine(cx, vb.y(22f), cx, vb.y(178f), axisPaint)

        // 3 concentric radar rings (middle ring dashed)
        canvas.drawCircle(cx, cy, vb.s(26f), strokePaint(0x88F472F4.toInt(), vb.s(2.0f)))
        canvas.drawCircle(
            cx,
            cy,
            vb.s(50f),
            strokePaint(0x64F472F4, vb.s(1.8f), floatArrayOf(vb.s(18f), vb.s(10f))),
        )
        canvas.drawCircle(cx, cy, vb.s(74f), strokePaint(0x46F472F4, vb.s(1.6f)))

        // Sweep arm
        val angle = Math.toRadians(-46.0)
        canvas.drawLine(
            cx,
            cy,
            vb.x(100f + cos(angle).toFloat() * 74f),
            vb.y(100f + sin(angle).toFloat() * 74f),
            strokePaint(0xCC33FFB0.toInt(), vb.s(2.4f)),
        )

        // Glowing discovery blips & core
        canvas.drawCircle(vb.x(138f), vb.y(72f), vb.s(4.2f), fillPaint(0xD8F472F4.toInt()))
        canvas.drawCircle(vb.x(64f), vb.y(124f), vb.s(3.2f), fillPaint(0xAA33FFB0.toInt()))
        canvas.drawCircle(cx, cy, vb.s(5.5f), fillPaint(0xEC33FFB0.toInt()))
    }

    private fun drawDeepCuts(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(0x46E879F9, 0x1A6366F1, Color.TRANSPARENT),
            floatArrayOf(0f, 0.56f, 1f),
        )

        // Dashed outer astrolabe ring + solid inner compass ring
        canvas.drawCircle(
            cx,
            cy,
            vb.s(72f),
            strokePaint(0x68F0ABFC, vb.s(1.8f), floatArrayOf(vb.s(8f), vb.s(7f))),
        )
        canvas.drawCircle(cx, cy, vb.s(44f), strokePaint(0x8CF0ABFC.toInt(), vb.s(2.0f)))

        // 4 cardinal compass ticks
        val tickPaint = strokePaint(0xAAFCF0FF.toInt(), vb.s(2.0f))
        canvas.drawLine(cx, vb.y(18f), cx, vb.y(28f), tickPaint)
        canvas.drawLine(cx, vb.y(172f), cx, vb.y(182f), tickPaint)
        canvas.drawLine(vb.x(18f), cy, vb.x(28f), cy, tickPaint)
        canvas.drawLine(vb.x(172f), cy, vb.x(182f), cy, tickPaint)

        // Smooth luminous 4-point compass star at dead center
        val star = buildSmoothFourPointStar(cx, cy, vb.s(48f), vb.s(3.6f))
        canvas.drawPath(star, fillPaint(0xB8F0ABFC.toInt()))
        canvas.drawPath(star, strokePaint(0xE8FAE8FF.toInt(), vb.s(1.4f)))
        canvas.drawCircle(cx, cy, vb.s(4.8f), fillPaint(0xF4FFFFFF.toInt()))
    }

    // =========================================================================
    // Curated Mix (1)
    // =========================================================================

    private fun drawCuratedMix(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(0x44F472F4, 0x1CA855F7, Color.TRANSPARENT),
            floatArrayOf(0f, 0.52f, 1f),
        )

        canvas.drawCircle(cx, cy, vb.s(32f), strokePaint(0x88F472F4.toInt(), vb.s(2.0f)))
        canvas.drawCircle(
            cx,
            cy,
            vb.s(54f),
            strokePaint(0x5CF472F4, vb.s(1.8f), floatArrayOf(vb.s(10f), vb.s(7f))),
        )
        canvas.drawCircle(cx, cy, vb.s(76f), strokePaint(0x3CF472F4, vb.s(1.5f)))

        val spark = buildSmoothFourPointStar(cx, cy, vb.s(26f), vb.s(2.4f))
        canvas.drawPath(spark, fillPaint(0xD8F5D0FE.toInt()))
        canvas.drawCircle(vb.x(138f), vb.y(62f), vb.s(4.0f), fillPaint(0xDD33FFB0.toInt()))
        canvas.drawCircle(vb.x(62f), vb.y(138f), vb.s(2.8f), fillPaint(0x99F472F4.toInt()))
    }

    // =========================================================================
    // Seasonals (13, including the 4 full redesigns)
    // =========================================================================

    private fun drawWinterHoliday(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(86f),
            intArrayOf(0x4AFFD166, 0x1E34D399, Color.TRANSPARENT),
            floatArrayOf(0f, 0.54f, 1f),
        )

        // Warm gold bokeh orbs
        drawRadialDisc(canvas, vb.x(54f), vb.y(134f), vb.s(28f), intArrayOf(0x4AFEF08A, 0x18FFD166, Color.TRANSPARENT), floatArrayOf(0f, 0.6f, 1f))
        drawRadialDisc(canvas, vb.x(148f), vb.y(126f), vb.s(22f), intArrayOf(0x42FEF08A, 0x14FFD166, Color.TRANSPARENT), floatArrayOf(0f, 0.6f, 1f))
        drawRadialDisc(canvas, cx, cy, vb.s(44f), intArrayOf(0x5AFEF08A, 0x22FFD166, Color.TRANSPARENT), floatArrayOf(0f, 0.58f, 1f))

        // Vertical & horizontal Bethlehem starlight flare beams
        val vRect = vb.rect(98.4f, 22f, 101.6f, 178f)
        val vPaint = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                0f,
                vRect.top,
                0f,
                vRect.bottom,
                intArrayOf(0x00FEF08A, 0xF0FFFBEB.toInt(), 0x00FEF08A),
                floatArrayOf(0f, 0.5f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRoundRect(vRect, vb.s(1.6f), vb.s(1.6f), vPaint)

        val hRect = vb.rect(28f, 98.4f, 172f, 101.6f)
        val hPaint = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                hRect.left,
                0f,
                hRect.right,
                0f,
                intArrayOf(0x00FEF08A, 0xF0FFFBEB.toInt(), 0x00FEF08A),
                floatArrayOf(0f, 0.5f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawRoundRect(hRect, vb.s(1.6f), vb.s(1.6f), hPaint)

        // Delicate diagonal flare rays
        val diagPaint = strokePaint(0x64FEF08A, vb.s(1.8f))
        canvas.drawLine(vb.x(74f), vb.y(74f), vb.x(126f), vb.y(126f), diagPaint)
        canvas.drawLine(vb.x(126f), vb.y(74f), vb.x(74f), vb.y(126f), diagPaint)

        // Star core & festive emerald/gold ornaments
        canvas.drawCircle(cx, cy, vb.s(5.5f), fillPaint(0xF6FFFBEB.toInt()))
        canvas.drawCircle(vb.x(50f), vb.y(58f), vb.s(3.0f), fillPaint(0xB86EE7B7.toInt()))
        canvas.drawCircle(vb.x(150f), vb.y(144f), vb.s(3.0f), fillPaint(0xB8FFD166.toInt()))
    }

    /**
     * FULL REDESIGN: Cascading Weeping-Willow Fireworks.
     * Parabolic gravity-drooping gold-ivory and magenta-champagne spark trails over a festive horizon glow.
     */
    private fun drawNewYearsEve(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(96f),
            vb.s(88f),
            intArrayOf(0x4AFDE047, 0x22F472F4, Color.TRANSPARENT),
            floatArrayOf(0f, 0.48f, 1f),
        )

        // Soft festive horizon shimmer near bottom of safe zone (radial fade so zero hard edge)
        canvas.save()
        canvas.scale(1.0f, 0.28f, vb.x(100f), vb.y(168f))
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(168f),
            vb.s(76f),
            intArrayOf(0x36FDE047, 0x18F472F4, Color.TRANSPARENT),
            floatArrayOf(0f, 0.55f, 1f),
        )
        canvas.restore()

        // 3 balanced cascading weeping-willow firework bursts optically centered around (100, 100)
        drawWillowBurst(
            canvas = canvas,
            vb = vb,
            cx = 108f,
            cy = 82f,
            rayCount = 14,
            maxR = 54f,
            gravity = 18f,
            primaryColor = 0xFFFDE047.toInt(),
            tipColor = 0xFFFFFBEB.toInt(),
        )
        drawWillowBurst(
            canvas = canvas,
            vb = vb,
            cx = 64f,
            cy = 122f,
            rayCount = 10,
            maxR = 36f,
            gravity = 12f,
            primaryColor = 0xFFF472F4.toInt(),
            tipColor = 0xFFFEF08A.toInt(),
        )
        drawWillowBurst(
            canvas = canvas,
            vb = vb,
            cx = 144f,
            cy = 128f,
            rayCount = 8,
            maxR = 26f,
            gravity = 9f,
            primaryColor = 0xFFFEF08A.toInt(),
            tipColor = 0xFFF472F4.toInt(),
        )
    }

    private fun willowPoint(
        cx: Float,
        cy: Float,
        ang: Double,
        radius: Float,
        gravity: Float,
        f: Float,
    ): Pair<Float, Float> {
        val r = radius * f.toDouble().pow(0.78).toFloat()
        val x = cx + cos(ang).toFloat() * r
        val y = cy + sin(ang).toFloat() * r + gravity * f * f
        return x to y
    }

    private fun drawWillowBurst(
        canvas: Canvas,
        vb: SquareViewBox,
        cx: Float,
        cy: Float,
        rayCount: Int,
        maxR: Float,
        gravity: Float,
        primaryColor: Int,
        tipColor: Int,
    ) {
        // Soft core bloom at burst origin
        drawRadialDisc(
            canvas,
            vb.x(cx),
            vb.y(cy),
            vb.s(maxR * 0.72f),
            intArrayOf(0x52FFFBEB, withAlpha(primaryColor, 0x36), withAlpha(primaryColor, 0x00)),
            floatArrayOf(0f, 0.45f, 1f),
        )

        val tailF = 0.14f
        val headF = 1.0f
        val segs = 10

        for (i in 0 until rayCount) {
            val ang = (i.toDouble() / rayCount) * 2.0 * PI + (i % 2) * 0.09
            val rScale = if (i % 2 == 0) 1.0f else 0.72f
            val rayMaxR = maxR * rScale * 0.94f
            val rayGrav = gravity * 0.85f

            val (sx, sy) = willowPoint(cx, cy, ang, rayMaxR, rayGrav, tailF)
            val (ex, ey) = willowPoint(cx, cy, ang, rayMaxR, rayGrav, headF)

            val path = Path()
            for (step in 0..segs) {
                val f = tailF + (headF - tailF) * (step.toFloat() / segs)
                val (px, py) = willowPoint(cx, cy, ang, rayMaxR, rayGrav, f)
                if (step == 0) path.moveTo(vb.x(px), vb.y(py)) else path.lineTo(vb.x(px), vb.y(py))
            }

            val rayPaint = strokePaint(Color.WHITE, vb.s(if (i % 2 == 0) 2.2f else 1.6f)).apply {
                shader = LinearGradient(
                    vb.x(sx),
                    vb.y(sy),
                    vb.x(ex),
                    vb.y(ey),
                    intArrayOf(
                        withAlpha(primaryColor, 0x00),
                        withAlpha(primaryColor, 0x8C),
                        withAlpha(tipColor, 0xE6),
                    ),
                    floatArrayOf(0f, 0.58f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(path, rayPaint)

            // Delicate luminous weeping spark tip
            canvas.drawCircle(
                vb.x(ex),
                vb.y(ey),
                vb.s(if (i % 2 == 0) 2.4f else 1.8f),
                fillPaint(0xE0FFFBEB.toInt()),
            )
        }
    }

    /**
     * FULL REDESIGN: Nordic Alpine Dusk Ridges & Warm Hearth Lantern.
     * Layered silhouetted alpine ridges nestled inside a circular dusk frame with a glowing warm
     * amber hearth lantern orb and calm frost specks above.
     */
    private fun drawCozyWinter(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            vb.y(106f),
            vb.s(88f),
            intArrayOf(0x4CFB923C, 0x1C93C5FD, Color.TRANSPARENT),
            floatArrayOf(0f, 0.54f, 1f),
        )

        // Frame the alpine dusk scene cleanly inside a centered circular medallion so edges never hard-clip
        val frameR = vb.s(82f)
        val clip = Path().apply { addCircle(cx, cy, frameR, Path.Direction.CW) }
        canvas.save()
        canvas.clipPath(clip)

        // Soft upper twilight aurora whisper
        val aurora = Path().apply {
            moveTo(vb.x(26f), vb.y(64f))
            cubicTo(vb.x(66f), vb.y(46f), vb.x(132f), vb.y(76f), vb.x(174f), vb.y(56f))
        }
        val auroraPaint = strokePaint(Color.WHITE, vb.s(9f)).apply {
            shader = LinearGradient(
                vb.x(26f),
                0f,
                vb.x(174f),
                0f,
                intArrayOf(0x0093C5FD, 0x36BAE6FD, 0x2EFDBA74, 0x0093C5FD),
                floatArrayOf(0f, 0.38f, 0.72f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawPath(aurora, auroraPaint)

        // Warm hearth lantern orb nestled softly behind the alpine saddle
        val ox = vb.x(100f)
        val oy = vb.y(104f)
        drawRadialDisc(
            canvas,
            ox,
            oy,
            vb.s(46f),
            intArrayOf(0x98FEEBC8.toInt(), 0x48FB923C, 0x00FB923C),
            floatArrayOf(0f, 0.45f, 1f),
        )
        canvas.drawCircle(ox, oy, vb.s(13f), fillPaint(0xC8FEF3C7.toInt()))

        // Far twilight alpine ridge silhouette + warm frosted peach rim
        val farRidge = Path().apply {
            moveTo(vb.x(14f), vb.y(186f))
            lineTo(vb.x(14f), vb.y(134f))
            cubicTo(vb.x(48f), vb.y(98f), vb.x(80f), vb.y(132f), vb.x(118f), vb.y(104f))
            cubicTo(vb.x(144f), vb.y(86f), vb.x(166f), vb.y(104f), vb.x(186f), vb.y(124f))
            lineTo(vb.x(186f), vb.y(186f))
            close()
        }
        val farFill = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                vb.x(14f),
                vb.y(100f),
                vb.x(186f),
                vb.y(168f),
                intArrayOf(0x36FDBA74, 0x2626193A, 0x42FDBA74),
                floatArrayOf(0f, 0.5f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawPath(farRidge, farFill)

        val farRim = Path().apply {
            moveTo(vb.x(14f), vb.y(134f))
            cubicTo(vb.x(48f), vb.y(98f), vb.x(80f), vb.y(132f), vb.x(118f), vb.y(104f))
            cubicTo(vb.x(144f), vb.y(86f), vb.x(166f), vb.y(104f), vb.x(186f), vb.y(124f))
        }
        canvas.drawPath(farRim, strokePaint(0x88FED7AA.toInt(), vb.s(2.0f)))

        // Near dark indigo snow ridge with delicate cool frost-blue rim
        val nearRidge = Path().apply {
            moveTo(vb.x(14f), vb.y(186f))
            lineTo(vb.x(14f), vb.y(152f))
            cubicTo(vb.x(58f), vb.y(126f), vb.x(98f), vb.y(124f), vb.x(138f), vb.y(144f))
            cubicTo(vb.x(160f), vb.y(154f), vb.x(174f), vb.y(146f), vb.x(186f), vb.y(140f))
            lineTo(vb.x(186f), vb.y(186f))
            close()
        }
        canvas.drawPath(nearRidge, fillPaint(0xD4140B26.toInt()))

        val nearRim = Path().apply {
            moveTo(vb.x(14f), vb.y(152f))
            cubicTo(vb.x(58f), vb.y(126f), vb.x(98f), vb.y(124f), vb.x(138f), vb.y(144f))
            cubicTo(vb.x(160f), vb.y(154f), vb.x(174f), vb.y(146f), vb.x(186f), vb.y(140f))
        }
        canvas.drawPath(nearRim, strokePaint(0x80BAE6FD.toInt(), vb.s(2.0f)))

        // Sparse calm sky frost specks above the ridges
        val frostSpecks = arrayOf(
            floatArrayOf(58f, 48f, 2.2f, 0.72f),
            floatArrayOf(100f, 36f, 2.6f, 0.80f),
            floatArrayOf(142f, 52f, 2.1f, 0.68f),
            floatArrayOf(78f, 74f, 1.8f, 0.60f),
            floatArrayOf(124f, 70f, 1.8f, 0.62f),
        )
        for (sp in frostSpecks) {
            canvas.drawCircle(
                vb.x(sp[0]),
                vb.y(sp[1]),
                vb.s(sp[2]),
                fillPaint(withAlpha(0xFFE0F2FE.toInt(), (255 * sp[3]).toInt())),
            )
        }

        canvas.restore()

        // Delicate warm-to-frost framing medallion hairline
        val ringPaint = strokePaint(Color.WHITE, vb.s(1.6f)).apply {
            shader = LinearGradient(
                0f,
                cy - frameR,
                0f,
                cy + frameR,
                intArrayOf(0x46BAE6FD, 0x52FDBA74, 0x36BAE6FD),
                floatArrayOf(0f, 0.55f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawCircle(cx, cy, frameR, ringPaint)
    }

    private fun drawLunarNewYear(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(0x4AFB7185, 0x26FBBF24, Color.TRANSPARENT),
            floatArrayOf(0f, 0.52f, 1f),
        )

        // Glowing golden lantern medallion core
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(38f),
            intArrayOf(0xB8FDE68A.toInt(), 0x56FBBF24, 0x18FB7185),
            floatArrayOf(0f, 0.70f, 1f),
        )

        // Inner gold ring + symmetric side lantern brackets
        canvas.drawCircle(cx, cy, vb.s(50f), strokePaint(0xB4FBBF24.toInt(), vb.s(2.2f)))
        val bracketPaint = strokePaint(0x78FBBF24, vb.s(2.0f))
        canvas.drawArc(vb.circleRect(100f, 100f, 68f), 136f, 88f, false, bracketPaint)
        canvas.drawArc(vb.circleRect(100f, 100f, 68f), -44f, 88f, false, bracketPaint)

        // Top hanging cord & bottom rose-coral tassel with luminous bead
        canvas.drawLine(cx, vb.y(18f), cx, vb.y(42f), strokePaint(0xB8FBBF24.toInt(), vb.s(2.2f)))
        canvas.drawLine(cx, vb.y(158f), cx, vb.y(180f), strokePaint(0xCCFDA4AF.toInt(), vb.s(2.2f)))
        canvas.drawCircle(cx, vb.y(180f), vb.s(4.0f), fillPaint(0xECFDA4AF.toInt()))
        canvas.drawCircle(cx, vb.y(18f), vb.s(2.8f), fillPaint(0xD8FBBF24.toInt()))
    }

    /**
     * FULL REDESIGN: Interlocking Rose-Gold & Lavender Twin Orbits with Luminous Central Vesica Lens.
     */
    private fun drawValentines(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(0x46F472B6, 0x1EC084FC, Color.TRANSPARENT),
            floatArrayOf(0f, 0.54f, 1f),
        )

        val lx = vb.x(80f)
        val rx = vb.x(120f)
        val orbitR = vb.s(44f)

        // Warm rose-lavender glow clipped strictly to the shared central vesica piscis lens
        val leftCircle = Path().apply { addCircle(lx, cy, orbitR, Path.Direction.CW) }
        val rightCircle = Path().apply { addCircle(rx, cy, orbitR, Path.Direction.CW) }
        canvas.save()
        canvas.clipPath(leftCircle)
        canvas.clipPath(rightCircle)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(44f),
            intArrayOf(0x9EFBCFE8.toInt(), 0x5CF472B6, 0x1CC084FC),
            floatArrayOf(0f, 0.55f, 1f),
        )
        canvas.restore()

        // Delicate outer champagne halo ring
        canvas.drawCircle(cx, cy, vb.s(74f), strokePaint(0x36FDE68A, vb.s(1.5f)))

        // Two crisp interlocking orbital rings (rose-gold left, soft lavender right)
        canvas.drawCircle(lx, cy, orbitR, strokePaint(0xB8F472B6.toInt(), vb.s(2.4f)))
        canvas.drawCircle(rx, cy, orbitR, strokePaint(0xAAD8B4FE.toInt(), vb.s(2.4f)))

        // Luminous trailing silk arcs leading to the twin orbital pearls
        val leftTrail = strokePaint(0xB8FBCFE8.toInt(), vb.s(3.0f))
        canvas.drawArc(vb.circleRect(80f, 100f, 44f), -96f, 46f, false, leftTrail)

        val rightTrail = strokePaint(0xAAE9D5FF.toInt(), vb.s(3.0f))
        canvas.drawArc(vb.circleRect(120f, 100f, 44f), 84f, 46f, false, rightTrail)

        // Twin orbital pearls placed symmetrically on opposite sides
        val angL = Math.toRadians(-50.0)
        val angR = Math.toRadians(130.0)
        val pLx = lx + cos(angL).toFloat() * orbitR
        val pLy = cy + sin(angL).toFloat() * orbitR
        val pRx = rx + cos(angR).toFloat() * orbitR
        val pRy = cy + sin(angR).toFloat() * orbitR

        drawRadialDisc(canvas, pLx, pLy, vb.s(10f), intArrayOf(0x70FBCFE8, Color.TRANSPARENT), floatArrayOf(0f, 1f))
        drawRadialDisc(canvas, pRx, pRy, vb.s(10f), intArrayOf(0x68E9D5FF, Color.TRANSPARENT), floatArrayOf(0f, 1f))
        canvas.drawCircle(pLx, pLy, vb.s(4.6f), fillPaint(0xF0FBCFE8.toInt()))
        canvas.drawCircle(pRx, pRy, vb.s(4.6f), fillPaint(0xECE9D5FF.toInt()))
    }

    private fun drawCarnival(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(100f),
            vb.s(84f),
            intArrayOf(0x42FDE047, 0x2033FFB0, Color.TRANSPARENT),
            floatArrayOf(0f, 0.50f, 1f),
        )

        // 3 sweeping parallel tricolor festival S-ribbons optically centered around (100, 100)
        val ribbons = arrayOf(
            Pair(
                Path().apply {
                    moveTo(vb.x(20f), vb.y(144f))
                    cubicTo(vb.x(64f), vb.y(86f), vb.x(122f), vb.y(116f), vb.x(176f), vb.y(38f))
                },
                strokePaint(0xCCFDE047.toInt(), vb.s(3.2f)),
            ),
            Pair(
                Path().apply {
                    moveTo(vb.x(26f), vb.y(158f))
                    cubicTo(vb.x(74f), vb.y(100f), vb.x(132f), vb.y(128f), vb.x(182f), vb.y(56f))
                },
                strokePaint(0xB833FFB0.toInt(), vb.s(2.8f)),
            ),
            Pair(
                Path().apply {
                    moveTo(vb.x(34f), vb.y(170f))
                    cubicTo(vb.x(84f), vb.y(116f), vb.x(140f), vb.y(142f), vb.x(184f), vb.y(76f))
                },
                strokePaint(0x9CF472F4.toInt(), vb.s(2.4f)),
            ),
        )
        for ((path, paint) in ribbons) {
            canvas.drawPath(path, paint)
        }

        // Balanced carnival diamond confetti jewels
        drawDiamond(canvas, vb, 98f, 52f, 9f, 11f, 0xDCFDE047.toInt())
        drawDiamond(canvas, vb, 58f, 92f, 7f, 8.5f, 0xCCF472F4.toInt())
        drawDiamond(canvas, vb, 144f, 136f, 8f, 9.5f, 0xCC33FFB0.toInt())
    }

    private fun drawCelticSpring(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(0x4634D399, 0x1810B981, Color.TRANSPARENT),
            floatArrayOf(0f, 0.55f, 1f),
        )

        // Outer and inner emerald knot rings
        canvas.drawCircle(cx, cy, vb.s(72f), strokePaint(0x4C6EE7B7, vb.s(1.8f)))
        canvas.drawCircle(cx, cy, vb.s(34f), strokePaint(0x6E34D399, vb.s(2.0f)))

        // 3 symmetrical interwoven Celtic triquetra lobes centered optically around (100, 100)
        val lobeFill = fillPaint(0x2234D399)
        val lobeStroke = strokePaint(0xCC6EE7B7.toInt(), vb.s(2.8f))
        val lobeRadius = 64f
        val ctrlRadius = 38f
        val ctrlSpread = 0.52

        for (i in 0 until 3) {
            val baseAng = Math.toRadians(i * 120.0 - 90.0)
            val tipX = 100f + cos(baseAng).toFloat() * lobeRadius
            val tipY = 100f + sin(baseAng).toFloat() * lobeRadius
            val c1X = 100f + cos(baseAng - ctrlSpread).toFloat() * ctrlRadius
            val c1Y = 100f + sin(baseAng - ctrlSpread).toFloat() * ctrlRadius
            val c2X = 100f + cos(baseAng + ctrlSpread).toFloat() * ctrlRadius
            val c2Y = 100f + sin(baseAng + ctrlSpread).toFloat() * ctrlRadius

            val lobe = Path().apply {
                moveTo(cx, cy)
                quadTo(vb.x(c1X), vb.y(c1Y), vb.x(tipX), vb.y(tipY))
                quadTo(vb.x(c2X), vb.y(c2Y), cx, cy)
                close()
            }
            canvas.drawPath(lobe, lobeFill)
            canvas.drawPath(lobe, lobeStroke)
        }

        // Luminous center knot pearl
        canvas.drawCircle(cx, cy, vb.s(5.4f), fillPaint(0xECA7F3D0.toInt()))
    }

    /**
     * FULL REDESIGN: Japanese-Inspired Cherry Blossom Bough & Sakura Canopy.
     * Graceful sage-mint bough sweeping across the safe zone with 3 layered asymmetric 5-petal
     * notched sakura blooms, pale-gold stamen clusters, sage-mint leaves, and drifting petals.
     */
    private fun drawSpring(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(96f),
            vb.s(86f),
            intArrayOf(0x3E6EE7B7, 0x24F9A8D4, Color.TRANSPARENT),
            floatArrayOf(0f, 0.50f, 1f),
        )

        // Graceful cherry-blossom bough sweeping cleanly across the safe zone with soft tapered fades
        val boughPaint = strokePaint(Color.WHITE, vb.s(2.6f)).apply {
            shader = LinearGradient(
                vb.x(178f),
                vb.y(32f),
                vb.x(26f),
                vb.y(148f),
                intArrayOf(0x006EE7B7, 0x9C6EE7B7.toInt(), 0x7CA7F3D0, 0x00A7F3D0),
                floatArrayOf(0f, 0.16f, 0.80f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        val bough = Path().apply {
            moveTo(vb.x(178f), vb.y(32f))
            cubicTo(vb.x(142f), vb.y(62f), vb.x(102f), vb.y(94f), vb.x(26f), vb.y(148f))
        }
        canvas.drawPath(bough, boughPaint)

        // Delicate secondary twig curving downward right
        val twig = Path().apply {
            moveTo(vb.x(126f), vb.y(76f))
            quadTo(vb.x(140f), vb.y(106f), vb.x(150f), vb.y(134f))
        }
        canvas.drawPath(twig, strokePaint(0x706EE7B7, vb.s(1.8f)))

        // Sage-mint leaves tucked behind blossoms
        drawSakuraLeaf(canvas, vb, 128f, 74f, 34f, 1.10f)
        drawSakuraLeaf(canvas, vb, 82f, 110f, -44f, 0.96f)
        drawSakuraLeaf(canvas, vb, 114f, 98f, 126f, 0.86f)

        // 3 layered asymmetric 5-petal notched sakura blooms balanced optically around (100, 100)
        drawSakuraBloom(canvas, vb, 104f, 90f, 1.42f, 12f)
        drawSakuraBloom(canvas, vb, 58f, 128f, 0.96f, 42f)
        drawSakuraBloom(canvas, vb, 146f, 126f, 0.82f, -20f)

        // Delicate drifting sakura petals completing optical balance
        drawFloatingSakuraPetal(canvas, vb, 54f, 60f, -28f, 1.2f, 0xB8FBCFE8.toInt())
        drawFloatingSakuraPetal(canvas, vb, 138f, 48f, 24f, 1.0f, 0x98F9A8D4.toInt())
        drawFloatingSakuraPetal(canvas, vb, 102f, 158f, 52f, 1.05f, 0xA8FBCFE8.toInt())
    }

    private fun drawSakuraBloom(
        canvas: Canvas,
        vb: SquareViewBox,
        cx: Float,
        cy: Float,
        scale: Float,
        rotDeg: Float,
    ) {
        val px = vb.x(cx)
        val py = vb.y(cy)
        val sc = vb.s(scale)

        canvas.save()
        canvas.translate(px, py)
        canvas.rotate(rotDeg)

        // Soft warm blush halo behind blossom
        drawRadialDisc(
            canvas,
            0f,
            0f,
            26f * sc,
            intArrayOf(0x46FBCFE8, 0x00F9A8D4),
            floatArrayOf(0f, 1f),
        )

        // 5 notched sakura petals
        for (i in 0 until 5) {
            canvas.save()
            canvas.rotate(i * 72f)
            val petal = Path().apply {
                moveTo(0f, -2.5f * sc)
                cubicTo(-8.5f * sc, -8f * sc, -9.5f * sc, -18f * sc, -2.2f * sc, -20.5f * sc)
                lineTo(0f, -18.0f * sc) // signature sakura petal notch
                lineTo(2.2f * sc, -20.5f * sc)
                cubicTo(9.5f * sc, -18f * sc, 8.5f * sc, -8f * sc, 0f, -2.5f * sc)
                close()
            }
            val pFill = fillPaint(Color.WHITE).apply {
                shader = RadialGradient(
                    0f,
                    -10f * sc,
                    16f * sc,
                    intArrayOf(0x88FDF2F8.toInt(), 0x56F9A8D4, 0x18F9A8D4),
                    floatArrayOf(0f, 0.65f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(petal, pFill)
            canvas.drawPath(petal, strokePaint(0x88FBCFE8.toInt(), (1.1f * sc).coerceAtLeast(1.2f)))
            canvas.restore()
        }

        // Pale-gold stamen cluster
        canvas.drawCircle(0f, 0f, 2.6f * sc, fillPaint(0xDCFEF08A.toInt()))
        val stamenDot = fillPaint(0xC8FEF9C3.toInt())
        for (i in 0 until 5) {
            val a = (i / 5.0) * 2.0 * PI + 0.3
            canvas.drawCircle(
                cos(a).toFloat() * 4.8f * sc,
                sin(a).toFloat() * 4.8f * sc,
                1.05f * sc,
                stamenDot,
            )
        }
        canvas.restore()
    }

    private fun drawSakuraLeaf(
        canvas: Canvas,
        vb: SquareViewBox,
        vx: Float,
        vy: Float,
        rotDeg: Float,
        scale: Float,
    ) {
        val sc = vb.s(scale)
        canvas.save()
        canvas.translate(vb.x(vx), vb.y(vy))
        canvas.rotate(rotDeg)
        val leaf = Path().apply {
            moveTo(0f, 0f)
            quadTo(8f * sc, -10f * sc, 0f, -24f * sc)
            quadTo(-8f * sc, -10f * sc, 0f, 0f)
            close()
        }
        canvas.drawPath(leaf, fillPaint(0x3C6EE7B7))
        canvas.drawPath(leaf, strokePaint(0x88A7F3D0.toInt(), (1.2f * sc).coerceAtLeast(1.3f)))
        canvas.restore()
    }

    private fun drawFloatingSakuraPetal(
        canvas: Canvas,
        vb: SquareViewBox,
        vx: Float,
        vy: Float,
        rotDeg: Float,
        scale: Float,
        color: Int,
    ) {
        val sc = vb.s(scale)
        canvas.save()
        canvas.translate(vb.x(vx), vb.y(vy))
        canvas.rotate(rotDeg)
        val petal = Path().apply {
            moveTo(0f, 4.5f * sc)
            cubicTo(-4.5f * sc, 1f * sc, -5f * sc, -4.5f * sc, -1.2f * sc, -5.5f * sc)
            lineTo(0f, -4.0f * sc)
            lineTo(1.2f * sc, -5.5f * sc)
            cubicTo(5f * sc, -4.5f * sc, 4.5f * sc, 1f * sc, 0f, 4.5f * sc)
            close()
        }
        canvas.drawPath(petal, fillPaint(color))
        canvas.restore()
    }

    private fun drawSummer(canvas: Canvas, vb: SquareViewBox) {
        val sx = vb.x(100f)
        val sy = vb.y(76f)
        drawRadialDisc(
            canvas,
            sx,
            sy,
            vb.s(86f),
            intArrayOf(0x52FB923C, 0x24FDE047, Color.TRANSPARENT),
            floatArrayOf(0f, 0.50f, 1f),
        )

        // Radiant sunset sun disc + halo ring
        val sunPaint = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                0f,
                vb.y(36f),
                0f,
                vb.y(116f),
                intArrayOf(0xD8FEF08A.toInt(), 0x7CFB923C, 0x22F472B6),
                floatArrayOf(0f, 0.65f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawCircle(sx, sy, vb.s(40f), sunPaint)
        canvas.drawCircle(sx, sy, vb.s(50f), strokePaint(0x5AFED7AA, vb.s(1.8f)))

        // 5 centered tapering horizon shimmer bars over warm dusk water
        val bars = arrayOf(
            Triple(164f, 128f, 0xB8FED7AA.toInt()),
            Triple(130f, 140f, 0x98FDBA74.toInt()),
            Triple(94f, 152f, 0x7CFDBA74),
            Triple(60f, 164f, 0x5EFDE047),
            Triple(34f, 175f, 0x44FDE047),
        )
        for ((w, vy, col) in bars) {
            val h = vb.s(2.8f)
            val rect = RectF(vb.x(100f - w / 2f), vb.y(vy), vb.x(100f + w / 2f), vb.y(vy) + h)
            canvas.drawRoundRect(rect, h / 2f, h / 2f, fillPaint(col))
        }
    }

    private fun drawSummerSolstice(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(86f),
            intArrayOf(0x4EFDE047, 0x22F472B6, Color.TRANSPARENT),
            floatArrayOf(0f, 0.48f, 1f),
        )

        // Dashed outer golden solar corona ring
        canvas.drawCircle(
            cx,
            cy,
            vb.s(56f),
            strokePaint(0x9CFDE047.toInt(), vb.s(3.4f), floatArrayOf(vb.s(2.6f), vb.s(12.0f))),
        )
        // Solid inner solar ring
        canvas.drawCircle(cx, cy, vb.s(32f), strokePaint(0x78FEF08A, vb.s(1.8f)))

        // Tilted (-22 deg) rose-gold elliptical planetary orbit
        canvas.save()
        canvas.rotate(-22f, cx, cy)
        canvas.drawOval(vb.rect(20f, 76f, 180f, 124f), strokePaint(0x98F9A8D4.toInt(), vb.s(2.2f)))
        canvas.restore()

        // Luminous sun core
        canvas.drawCircle(cx, cy, vb.s(16f), fillPaint(0x70FEF08A))
        canvas.drawCircle(cx, cy, vb.s(7.2f), fillPaint(0xECFFFBEB.toInt()))

        // Orbiting golden solstice planet at right apex of tilted ellipse
        val tiltRad = Math.toRadians(-22.0)
        val px = 100f + cos(tiltRad).toFloat() * 80f
        val py = 100f + sin(tiltRad).toFloat() * 80f
        canvas.drawCircle(vb.x(px), vb.y(py), vb.s(4.2f), fillPaint(0xECFDE047.toInt()))
    }

    private fun drawLateSummerReset(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(104f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(0x46F0ABFC, 0x22FB923C, Color.TRANSPARENT),
            floatArrayOf(0f, 0.50f, 1f),
        )

        // Upper violet-to-amber equinox half-disc
        val domePaint = fillPaint(Color.WHITE).apply {
            shader = LinearGradient(
                0f,
                vb.y(54f),
                0f,
                cy,
                intArrayOf(0xB8F0ABFC.toInt(), 0x52FB923C),
                floatArrayOf(0f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawArc(vb.circleRect(100f, 104f, 50f), 180f, 180f, true, domePaint)

        // Lower dashed mirrored reflection arc
        canvas.drawArc(
            vb.circleRect(100f, 104f, 50f),
            0f,
            180f,
            false,
            strokePaint(0x88FDBA74.toInt(), vb.s(2.2f), floatArrayOf(vb.s(6f), vb.s(7f))),
        )

        // Main horizon line + subtle water reflections
        val horizonPaint = strokePaint(Color.WHITE, vb.s(2.2f)).apply {
            shader = LinearGradient(
                vb.x(16f),
                cy,
                vb.x(184f),
                cy,
                intArrayOf(0x00F0ABFC, 0xCCF0ABFC.toInt(), 0x00F0ABFC),
                floatArrayOf(0f, 0.5f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawLine(vb.x(16f), cy, vb.x(184f), cy, horizonPaint)
        canvas.drawLine(vb.x(46f), vb.y(158f), vb.x(154f), vb.y(158f), strokePaint(0x5AF0ABFC, vb.s(1.8f)))
        canvas.drawLine(vb.x(68f), vb.y(172f), vb.x(132f), vb.y(172f), strokePaint(0x46FDBA74, vb.s(1.6f)))
    }

    private fun drawAutumn(canvas: Canvas, vb: SquareViewBox) {
        drawRadialDisc(
            canvas,
            vb.x(100f),
            vb.y(100f),
            vb.s(84f),
            intArrayOf(0x46F59E0B, 0x1EEA580C, Color.TRANSPARENT),
            floatArrayOf(0f, 0.52f, 1f),
        )

        // Sweeping golden autumn breeze curve
        val breeze = Path().apply {
            moveTo(vb.x(20f), vb.y(148f))
            quadTo(vb.x(98f), vb.y(116f), vb.x(180f), vb.y(52f))
        }
        val breezePaint = strokePaint(Color.WHITE, vb.s(2.0f)).apply {
            shader = LinearGradient(
                vb.x(20f),
                vb.y(148f),
                vb.x(180f),
                vb.y(52f),
                intArrayOf(0x00FBBF24, 0x7CFBBF24, 0x00FBBF24),
                floatArrayOf(0f, 0.5f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        canvas.drawPath(breeze, breezePaint)

        // 3 crisp faceted amber/orange diamond autumn leaves balanced optically around (100, 100)
        drawFacetLeaf(canvas, vb, 108f, 78f, -24f, 1.35f, 0x42FBBF24, 0xCCFBBF24.toInt(), 0xA8FDE68A.toInt())
        drawFacetLeaf(canvas, vb, 58f, 120f, 16f, 1.02f, 0x38FB923C, 0xB4FDBA74.toInt(), 0x90FED7AA.toInt())
        drawFacetLeaf(canvas, vb, 146f, 130f, -38f, 0.78f, 0x34F59E0B, 0x98FBBF24.toInt(), 0x7CFDE68A)
    }

    private fun drawFacetLeaf(
        canvas: Canvas,
        vb: SquareViewBox,
        cx: Float,
        cy: Float,
        rotDeg: Float,
        scale: Float,
        fillCol: Int,
        strokeCol: Int,
        spineCol: Int,
    ) {
        val sc = vb.s(scale)
        canvas.save()
        canvas.translate(vb.x(cx), vb.y(cy))
        canvas.rotate(rotDeg)
        val poly = Path().apply {
            moveTo(0f, -26f * sc)
            lineTo(14f * sc, 0f)
            lineTo(0f, 26f * sc)
            lineTo(-14f * sc, 0f)
            close()
        }
        canvas.drawPath(poly, fillPaint(fillCol))
        canvas.drawPath(poly, strokePaint(strokeCol, (1.8f * sc).coerceAtLeast(1.8f)))
        canvas.drawLine(0f, -26f * sc, 0f, 26f * sc, strokePaint(spineCol, (1.4f * sc).coerceAtLeast(1.4f)))
        canvas.restore()
    }

    private fun drawHalloween(canvas: Canvas, vb: SquareViewBox) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(86f),
            intArrayOf(0x4CF97316, 0x26A855F7, Color.TRANSPARENT),
            floatArrayOf(0f, 0.52f, 1f),
        )

        // Radiant burnt-orange eclipse corona
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(76f),
            intArrayOf(0x98FB923C.toInt(), 0x7CF97316, 0x28F97316, Color.TRANSPARENT),
            floatArrayOf(0f, 0.54f, 0.74f, 1f),
        )

        // Outer amber bloom rim + crisp inner eclipse ring
        canvas.drawCircle(cx, cy, vb.s(46f), strokePaint(0x52F97316, vb.s(7.5f)))
        canvas.drawCircle(cx, cy, vb.s(44f), strokePaint(0xDCFB923C.toInt(), vb.s(2.8f)))

        // Deep dark-violet eclipsing moon disc slightly offset to reveal glowing crescent rim
        canvas.drawCircle(vb.x(106f), vb.y(96f), vb.s(41f), fillPaint(0xFF160822.toInt()))

        // Twin balanced twilight purple & orange stars
        canvas.drawCircle(vb.x(40f), vb.y(52f), vb.s(2.8f), fillPaint(0xB8C084FC.toInt()))
        canvas.drawCircle(vb.x(160f), vb.y(148f), vb.s(2.6f), fillPaint(0xB8FB923C.toInt()))
    }

    // =========================================================================
    // Daily Mixes (9: Core 1..6 + Specialty Musicals / Holiday / Kids)
    // =========================================================================

    private fun drawDailyMixCore(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(withAlpha(p.accent, 0x42), withAlpha(p.accentSoft, 0x1A), Color.TRANSPARENT),
            floatArrayOf(0f, 0.54f, 1f),
        )

        // Concentric vinyl-groove rings optically framing the centered "01".."06" watermark
        canvas.drawCircle(cx, cy, vb.s(76f), strokePaint(withAlpha(p.accent, 0x4C), vb.s(1.8f)))
        canvas.drawCircle(
            cx,
            cy,
            vb.s(62f),
            strokePaint(
                withAlpha(p.accentSoft, 0x6A),
                vb.s(2.0f),
                floatArrayOf(vb.s(14f), vb.s(9f)),
            ),
        )
        canvas.drawCircle(cx, cy, vb.s(46f), fillPaint(withAlpha(p.accent, 0x1E)))
        canvas.drawCircle(cx, cy, vb.s(46f), strokePaint(withAlpha(p.accent, 0x9C), vb.s(2.4f)))

        // Symmetric diagonal orbital pips to keep optical mass dead-center
        canvas.drawCircle(vb.x(154f), vb.y(46f), vb.s(4.2f), fillPaint(withAlpha(p.accent, 0xE2)))
        canvas.drawCircle(vb.x(46f), vb.y(154f), vb.s(4.2f), fillPaint(withAlpha(p.accentSoft, 0xD2)))
    }

    private fun drawDailyMixMusical(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(86f),
            intArrayOf(withAlpha(p.accent, 0x48), withAlpha(p.accentSoft, 0x1E), Color.TRANSPARENT),
            floatArrayOf(0f, 0.54f, 1f),
        )

        // Symmetric stage spotlight rays intersecting at dead-center
        val rayPaint = strokePaint(withAlpha(p.accentSoft, 0x42), vb.s(10f))
        canvas.drawLine(vb.x(42f), vb.y(38f), vb.x(158f), vb.y(162f), rayPaint)
        canvas.drawLine(vb.x(158f), vb.y(38f), vb.x(42f), vb.y(162f), rayPaint)

        // Double velvet-stage proscenium halo rings
        canvas.drawCircle(cx, cy, vb.s(74f), strokePaint(withAlpha(p.accentSoft, 0x58), vb.s(1.8f)))
        canvas.drawCircle(
            cx,
            cy,
            vb.s(54f),
            strokePaint(
                withAlpha(p.accent, 0x7A),
                vb.s(2.2f),
                floatArrayOf(vb.s(4f), vb.s(10f)),
            ),
        )

        // Centered radiant marquee star
        val star = buildSmoothFourPointStar(cx, cy, vb.s(44f), vb.s(4.4f))
        canvas.drawPath(star, fillPaint(withAlpha(p.accent, 0x4C)))
        canvas.drawPath(star, strokePaint(withAlpha(p.accent, 0xEA), vb.s(2.6f)))
        canvas.drawCircle(cx, cy, vb.s(6.5f), fillPaint(0xF0FFFBEB.toInt()))

        // 4 symmetric marquee bulbs on the outer ring
        val bulbAngles = doubleArrayOf(45.0, 135.0, 225.0, 315.0)
        for (deg in bulbAngles) {
            val rad = Math.toRadians(deg)
            val bx = 100f + cos(rad).toFloat() * 74f
            val by = 100f + sin(rad).toFloat() * 74f
            canvas.drawCircle(vb.x(bx), vb.y(by), vb.s(3.8f), fillPaint(withAlpha(p.accent, 0xE6)))
        }
    }

    private fun drawDailyMixHoliday(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(86f),
            intArrayOf(withAlpha(p.accent, 0x46), withAlpha(p.accentSoft, 0x20), Color.TRANSPARENT),
            floatArrayOf(0f, 0.56f, 1f),
        )

        // Pine-mint outer wreath ring + dashed warm gold garland ring
        canvas.drawCircle(cx, cy, vb.s(72f), strokePaint(withAlpha(p.accentSoft, 0x72), vb.s(2.6f)))
        canvas.drawCircle(
            cx,
            cy,
            vb.s(56f),
            strokePaint(
                withAlpha(p.accent, 0x82),
                vb.s(2.0f),
                floatArrayOf(vb.s(8f), vb.s(8f)),
            ),
        )

        // Centered 8-point festive holiday star
        val star = buildStarPath(cx, cy, vb.s(46f), vb.s(18f), 8)
        canvas.drawPath(star, fillPaint(withAlpha(p.accent, 0x3C)))
        canvas.drawPath(star, strokePaint(withAlpha(p.accent, 0xE8), vb.s(2.6f)))
        canvas.drawCircle(cx, cy, vb.s(6.2f), fillPaint(0xF0FFFBEB.toInt()))

        // 4 symmetric cardinal ornaments on the wreath ring
        canvas.drawCircle(cx, vb.y(28f), vb.s(4.2f), fillPaint(withAlpha(p.accent, 0xEA)))
        canvas.drawCircle(cx, vb.y(172f), vb.s(4.2f), fillPaint(withAlpha(p.accent, 0xEA)))
        canvas.drawCircle(vb.x(28f), cy, vb.s(4.2f), fillPaint(withAlpha(p.accentSoft, 0xE2)))
        canvas.drawCircle(vb.x(172f), cy, vb.s(4.2f), fillPaint(withAlpha(p.accentSoft, 0xE2)))
    }

    private fun drawDailyMixKids(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        drawRadialDisc(
            canvas,
            cx,
            cy,
            vb.s(84f),
            intArrayOf(withAlpha(p.accent, 0x44), withAlpha(p.accentSoft, 0x22), Color.TRANSPARENT),
            floatArrayOf(0f, 0.56f, 1f),
        )

        // Playful intersecting symmetric orbital rings
        canvas.save()
        canvas.rotate(-28f, cx, cy)
        canvas.drawOval(vb.rect(24f, 64f, 176f, 136f), strokePaint(withAlpha(p.accentSoft, 0x86), vb.s(2.4f)))
        canvas.restore()

        canvas.save()
        canvas.rotate(28f, cx, cy)
        canvas.drawOval(vb.rect(24f, 64f, 176f, 136f), strokePaint(withAlpha(p.accent, 0x86), vb.s(2.4f)))
        canvas.restore()

        // Cheerful centered 5-point star (slight +2 optical offset for 5-point visual balance)
        val star = buildStarPath(cx, vb.y(102f), vb.s(38f), vb.s(17f), 5)
        canvas.drawPath(star, fillPaint(withAlpha(p.accent, 0x46)))
        canvas.drawPath(star, strokePaint(withAlpha(p.accent, 0xEC), vb.s(3.0f)))

        // 4 symmetric colorful satellite bubbles
        canvas.drawCircle(vb.x(44f), vb.y(48f), vb.s(5.4f), fillPaint(withAlpha(p.accent, 0xE6)))
        canvas.drawCircle(vb.x(156f), vb.y(152f), vb.s(5.4f), fillPaint(withAlpha(p.accent, 0xE6)))
        canvas.drawCircle(vb.x(156f), vb.y(48f), vb.s(4.6f), fillPaint(withAlpha(p.accentSoft, 0xE2)))
        canvas.drawCircle(vb.x(44f), vb.y(152f), vb.s(4.6f), fillPaint(withAlpha(p.accentSoft, 0xE2)))
    }

    // =========================================================================
    // Android Auto-Specific Browse Categories
    // =========================================================================

    private fun drawTriage(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        canvas.drawCircle(cx, cy, vb.s(70f), strokePaint(withAlpha(p.accentSoft, 0x62), vb.s(2.0f)))
        val spark = buildSmoothFourPointStar(cx, cy, vb.s(60f), vb.s(5.0f))
        canvas.drawPath(spark, fillPaint(withAlpha(p.accent, 0x38)))
        canvas.drawPath(spark, strokePaint(withAlpha(p.accent, 0xDC), vb.s(3.0f)))
        canvas.drawCircle(vb.x(148f), vb.y(52f), vb.s(5.0f), fillPaint(withAlpha(p.accent, 0xEA)))
        canvas.drawCircle(vb.x(52f), vb.y(148f), vb.s(4.0f), fillPaint(withAlpha(p.accentSoft, 0xD8)))
    }

    private fun drawStarred(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(102f) // Slight +2 virtual optical offset because 5-point stars feel visually top-heavy
        canvas.drawCircle(vb.x(100f), vb.y(100f), vb.s(74f), strokePaint(withAlpha(p.accentSoft, 0x62), vb.s(2.0f)))
        val star = buildStarPath(cx, cy, vb.s(56f), vb.s(24f), 5)
        canvas.drawPath(star, fillPaint(withAlpha(p.accent, 0x42)))
        canvas.drawPath(star, strokePaint(withAlpha(p.accent, 0xE6), vb.s(3.4f)))
    }

    private fun drawOffline(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        canvas.drawCircle(cx, cy, vb.s(68f), fillPaint(withAlpha(p.accent, 0x2A)))
        canvas.drawCircle(cx, cy, vb.s(68f), strokePaint(withAlpha(p.accent, 0xDC), vb.s(3.4f)))
        val arrowPaint = strokePaint(withAlpha(p.accent, 0xEC), vb.s(4.4f))
        val arrow = Path().apply {
            moveTo(cx, vb.y(62f))
            lineTo(cx, vb.y(118f))
            moveTo(vb.x(76f), vb.y(96f))
            lineTo(cx, vb.y(120f))
            lineTo(vb.x(124f), vb.y(96f))
        }
        canvas.drawPath(arrow, arrowPaint)
        canvas.drawLine(vb.x(72f), vb.y(136f), vb.x(128f), vb.y(136f), arrowPaint)
    }

    private fun drawShuffle(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val wave1 = Path().apply {
            moveTo(vb.x(26f), vb.y(64f))
            cubicTo(vb.x(80f), vb.y(64f), vb.x(120f), vb.y(136f), vb.x(174f), vb.y(136f))
        }
        val wave2 = Path().apply {
            moveTo(vb.x(26f), vb.y(136f))
            cubicTo(vb.x(80f), vb.y(136f), vb.x(120f), vb.y(64f), vb.x(174f), vb.y(64f))
        }
        canvas.drawPath(wave1, strokePaint(withAlpha(p.accent, 0xE2), vb.s(5.4f)))
        canvas.drawPath(wave2, strokePaint(withAlpha(p.accentSoft, 0xD8), vb.s(5.4f)))
        canvas.drawCircle(vb.x(174f), vb.y(64f), vb.s(6.2f), fillPaint(withAlpha(p.accentSoft, 0xF0)))
        canvas.drawCircle(vb.x(174f), vb.y(136f), vb.s(6.2f), fillPaint(withAlpha(p.accent, 0xF0)))
    }

    private fun drawMoodUpbeat(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val heights = floatArrayOf(46f, 88f, 120f, 74f, 96f)
        val barW = 16f
        val gap = 11f
        val totalW = heights.size * barW + (heights.size - 1) * gap
        var vx = 100f - totalW / 2f
        for (h in heights) {
            val top = 100f - h / 2f
            val rect = vb.rect(vx, top, vx + barW, top + h)
            val paint = fillPaint(Color.WHITE).apply {
                shader = LinearGradient(
                    0f,
                    rect.top,
                    0f,
                    rect.bottom,
                    intArrayOf(withAlpha(p.accentSoft, 0xE6), withAlpha(p.accent, 0xD8)),
                    floatArrayOf(0f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            val cr = vb.s(barW / 2f)
            canvas.drawRoundRect(rect, cr, cr, paint)
            vx += barW + gap
        }
    }

    private fun drawMoodChill(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        for (layer in -1..1) {
            val path = Path()
            val baseY = 100f + layer * 26f
            val amp = 12f
            val startX = 18f
            val endX = 182f
            val steps = 36
            for (i in 0..steps) {
                val t = i.toFloat() / steps
                val vx = startX + (endX - startX) * t
                val vy = baseY + (sin(t * 2.0 * PI + layer * 0.9) * amp).toFloat()
                if (i == 0) path.moveTo(vb.x(vx), vb.y(vy)) else path.lineTo(vb.x(vx), vb.y(vy))
            }
            val isMid = layer == 0
            val paint = strokePaint(Color.WHITE, vb.s(if (isMid) 3.6f else 2.2f)).apply {
                shader = LinearGradient(
                    vb.x(startX),
                    0f,
                    vb.x(endX),
                    0f,
                    intArrayOf(
                        withAlpha(p.accent, 0x00),
                        withAlpha(if (isMid) p.accent else p.accentSoft, if (isMid) 0xDC else 0x84),
                        withAlpha(if (isMid) p.accent else p.accentSoft, if (isMid) 0xDC else 0x84),
                        withAlpha(p.accent, 0x00),
                    ),
                    floatArrayOf(0f, 0.18f, 0.82f, 1f),
                    Shader.TileMode.CLAMP,
                )
            }
            canvas.drawPath(path, paint)
        }
    }

    private fun drawGenre(canvas: Canvas, vb: SquareViewBox, p: SleevePalette, slug: String) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        for (i in 1..3) {
            canvas.drawCircle(cx, cy, vb.s(30f + i * 16f), strokePaint(withAlpha(p.accentSoft, 0x62 - i * 0x10), vb.s(1.8f)))
        }
        canvas.drawCircle(cx, cy, vb.s(32f), fillPaint(withAlpha(p.accent, 0x2C)))
        canvas.drawCircle(cx, cy, vb.s(32f), strokePaint(withAlpha(p.accent, 0xDC), vb.s(2.8f)))
        val label = slug.removePrefix("genre:").trim().take(2).uppercase(Locale.ROOT)
        if (label.isNotEmpty()) {
            val tp = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = withAlpha(p.accent, 0xF0)
                textSize = vb.s(28f)
                typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD)
                textAlign = Paint.Align.LEFT
            }
            drawOpticallyCenteredText(canvas, label, cx, cy, tp)
        }
    }

    private fun drawFallbackArtist(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        canvas.drawCircle(cx, cy, vb.s(70f), strokePaint(withAlpha(p.accentSoft, 0x5C), vb.s(2.0f)))
        canvas.drawCircle(cx, vb.y(82f), vb.s(22f), fillPaint(withAlpha(p.accent, 0x32)))
        canvas.drawCircle(cx, vb.y(82f), vb.s(22f), strokePaint(withAlpha(p.accent, 0xDC), vb.s(3.2f)))
        canvas.drawArc(
            vb.rect(56f, 112f, 144f, 174f),
            195f,
            150f,
            false,
            strokePaint(withAlpha(p.accent, 0xDC), vb.s(3.2f)),
        )
    }

    private fun drawFallbackVinyl(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        canvas.drawCircle(cx, cy, vb.s(74f), fillPaint(withAlpha(p.accent, 0x26)))
        canvas.drawCircle(cx, cy, vb.s(74f), strokePaint(withAlpha(p.accent, 0xDC), vb.s(3.0f)))
        canvas.drawCircle(cx, cy, vb.s(52f), strokePaint(withAlpha(p.accentSoft, 0x60), vb.s(1.8f)))
        canvas.drawCircle(cx, cy, vb.s(26f), strokePaint(withAlpha(p.accent, 0xCC), vb.s(2.4f)))
        canvas.drawCircle(cx, cy, vb.s(7.5f), fillPaint(withAlpha(p.accent, 0xEC)))
    }

    private fun drawFallbackPlaylist(canvas: Canvas, vb: SquareViewBox, p: SleevePalette) {
        val cx = vb.x(100f)
        val cy = vb.y(100f)
        canvas.drawCircle(cx, cy, vb.s(70f), strokePaint(withAlpha(p.accentSoft, 0x5E), vb.s(2.0f)))
        val linePaint = strokePaint(withAlpha(p.accent, 0xDC), vb.s(4.2f))
        canvas.drawLine(vb.x(56f), vb.y(76f), vb.x(144f), vb.y(76f), linePaint)
        canvas.drawLine(vb.x(56f), cy, vb.x(128f), cy, linePaint)
        canvas.drawLine(vb.x(56f), vb.y(124f), vb.x(112f), vb.y(124f), linePaint)
        canvas.drawCircle(vb.x(136f), vb.y(124f), vb.s(7.0f), fillPaint(withAlpha(p.accent, 0xEC)))
    }

    // =========================================================================
    // Geometry Helpers
    // =========================================================================

    private fun drawDiamond(
        canvas: Canvas,
        vb: SquareViewBox,
        cx: Float,
        cy: Float,
        rx: Float,
        ry: Float,
        color: Int,
    ) {
        val path = Path().apply {
            moveTo(vb.x(cx), vb.y(cy - ry))
            lineTo(vb.x(cx + rx), vb.y(cy))
            lineTo(vb.x(cx), vb.y(cy + ry))
            lineTo(vb.x(cx - rx), vb.y(cy))
            close()
        }
        canvas.drawPath(path, fillPaint(color))
    }

    private fun buildSmoothFourPointStar(cx: Float, cy: Float, outerR: Float, waist: Float): Path =
        Path().apply {
            moveTo(cx, cy - outerR)
            quadTo(cx + waist, cy - waist, cx + outerR, cy)
            quadTo(cx + waist, cy + waist, cx, cy + outerR)
            quadTo(cx - waist, cy + waist, cx - outerR, cy)
            quadTo(cx - waist, cy - waist, cx, cy - outerR)
            close()
        }

    private fun buildSharpFourPointStar(cx: Float, cy: Float, outerR: Float, innerR: Float): Path =
        Path().apply {
            moveTo(cx, cy - outerR)
            lineTo(cx + innerR, cy - innerR)
            lineTo(cx + outerR, cy)
            lineTo(cx + innerR, cy + innerR)
            lineTo(cx, cy + outerR)
            lineTo(cx - innerR, cy + innerR)
            lineTo(cx - outerR, cy)
            lineTo(cx - innerR, cy - innerR)
            close()
        }

    private fun buildStarPath(cx: Float, cy: Float, outerR: Float, innerR: Float, points: Int): Path {
        val path = Path()
        val step = PI / points
        for (i in 0 until points * 2) {
            val r = if (i % 2 == 0) outerR else innerR
            val angle = i * step - PI / 2.0
            val x = cx + (cos(angle) * r).toFloat()
            val y = cy + (sin(angle) * r).toFloat()
            if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
        }
        path.close()
        return path
    }

    // =========================================================================
    // Palettes (Exact Midnight Studio Palette Match to MixSleeveArtwork.kt)
    // =========================================================================

    private fun paletteForSlug(slug: String): SleevePalette = when (slug) {
        // Weather (4)
        "rainy_day" -> SleevePalette(0xFF0E213D.toInt(), 0xFF161836.toInt(), 0xFF110921.toInt(), 0.52f, 0xFF93C5FD.toInt(), 0xFF7DB9FF.toInt(), "rainy_day")
        "snow_day" -> SleevePalette(0xFF15263A.toInt(), 0xFF1C1A38.toInt(), 0xFF130B24.toInt(), 0.56f, 0xFFBAE6FD.toInt(), 0xFFE0F2FE.toInt(), "snow_day")
        "storm_night" -> SleevePalette(0xFF0D0A1F.toInt(), 0xFF19133A.toInt(), 0xFF0E172E.toInt(), 0.48f, 0xFFC4B5FD.toInt(), 0xFF38BDF8.toInt(), "storm_night")
        "sunny_day" -> SleevePalette(0xFF3C1E14.toInt(), 0xFF2A1328.toInt(), 0xFF160922.toInt(), 0.56f, 0xFFFCD34D.toInt(), 0xFFFB923C.toInt(), "sunny_day")

        // Moments & Weekdays (8)
        "drive" -> SleevePalette(0xFF121C2E.toInt(), 0xFF1B0E30.toInt(), 0xFF120720.toInt(), 0.58f, 0xFF33FFB0.toInt(), 0xFF93C5FD.toInt(), "drive")
        "morning" -> SleevePalette(0xFF341926.toInt(), 0xFF221030.toInt(), 0xFF120820.toInt(), 0.56f, 0xFFFDA4AF.toInt(), 0xFFFB923C.toInt(), "morning")
        "focus" -> SleevePalette(0xFF0F2034.toInt(), 0xFF151434.toInt(), 0xFF100820.toInt(), 0.55f, 0xFF5EEAD4.toInt(), 0xFF38BDF8.toInt(), "focus")
        "evening_unwind" -> SleevePalette(0xFF2D1426.toInt(), 0xFF1D0D2D.toInt(), 0xFF120720.toInt(), 0.55f, 0xFFFDBA74.toInt(), 0xFFE879F9.toInt(), "evening_unwind")
        "dinner_groove" -> SleevePalette(0xFF341322.toInt(), 0xFF220E2E.toInt(), 0xFF130820.toInt(), 0.56f, 0xFFFBBF24.toInt(), 0xFFFB7185.toInt(), "dinner_groove")
        "friday_night" -> SleevePalette(0xFF2D0D3D.toInt(), 0xFF1D0C35.toInt(), 0xFF110722.toInt(), 0.55f, 0xFFF472F4.toInt(), 0xFF33FFB0.toInt(), "friday_night")
        "late_night" -> SleevePalette(0xFF230D38.toInt(), 0xFF160A2C.toInt(), 0xFF0C051A.toInt(), 0.52f, 0xFFD8B4FE.toInt(), 0xFF7DD3FC.toInt(), "late_night")
        "sunday_morning" -> SleevePalette(0xFF2E1B16.toInt(), 0xFF1E1129.toInt(), 0xFF120820.toInt(), 0.58f, 0xFFFED7AA.toInt(), 0xFFF59E0B.toInt(), "sunday_morning")

        // Collection & Decades (5)
        "forgotten_gems" -> SleevePalette(0xFF2D1E17.toInt(), 0xFF1C1028.toInt(), 0xFF140920.toInt(), 0.64f, 0xFFFFD166.toInt(), 0xFFFBBF24.toInt(), "forgotten_gems")
        "fresh_arrivals" -> SleevePalette(0xFF0D2825.toInt(), 0xFF15102B.toInt(), 0xFF110820.toInt(), 0.64f, 0xFF33FFB0.toInt(), 0xFF6EE7B7.toInt(), "fresh_arrivals")
        "decade_80s" -> SleevePalette(0xFF32103D.toInt(), 0xFF1A1038.toInt(), 0xFF0F162E.toInt(), 0.56f, 0xFFF472F4.toInt(), 0xFF22D3EE.toInt(), "decade_80s", "80s")
        "decade_90s" -> SleevePalette(0xFF2A181E.toInt(), 0xFF1D1228.toInt(), 0xFF13091F.toInt(), 0.62f, 0xFFFDA4AF.toInt(), 0xFFFB7185.toInt(), "decade_90s", "90s")
        "decade_2000s" -> SleevePalette(0xFF13233E.toInt(), 0xFF1A1236.toInt(), 0xFF130922.toInt(), 0.58f, 0xFF7DD3FC.toInt(), 0xFFC084FC.toInt(), "decade_2000s", "00s")

        // Rolling (3)
        "comfort" -> SleevePalette(0xFF122826.toInt(), 0xFF16112D.toInt(), 0xFF110820.toInt(), 0.62f, 0xFF33FFB0.toInt(), 0xFF5EEAD4.toInt(), "comfort")
        "weekly_radar" -> SleevePalette(0xFF271238.toInt(), 0xFF190F32.toInt(), 0xFF101628.toInt(), 0.58f, 0xFFF472F4.toInt(), 0xFF33FFB0.toInt(), "weekly_radar")
        "deep_cuts" -> SleevePalette(0xFF2F1038.toInt(), 0xFF1C0C34.toInt(), 0xFF110722.toInt(), 0.58f, 0xFFF0ABFC.toInt(), 0xFFE879F9.toInt(), "deep_cuts")

        // Curated (1)
        "curated_mix" -> SleevePalette(0xFF24103A.toInt(), 0xFF190C2E.toInt(), 0xFF110720.toInt(), 0.56f, 0xFFF472F4.toInt(), 0xFF33FFB0.toInt(), "curated_mix")

        // Seasonals (13)
        "winter_holiday" -> SleevePalette(0xFF2C1220.toInt(), 0xFF181A2E.toInt(), 0xFF0F1920.toInt(), 0.55f, 0xFFFFD166.toInt(), 0xFF34D399.toInt(), "winter_holiday")
        "new_years_eve" -> SleevePalette(0xFF2A1834.toInt(), 0xFF1A0F32.toInt(), 0xFF110720.toInt(), 0.56f, 0xFFFDE047.toInt(), 0xFFF472F4.toInt(), "new_years_eve")
        "cozy_winter" -> SleevePalette(0xFF2A191A.toInt(), 0xFF1A1530.toInt(), 0xFF110922.toInt(), 0.56f, 0xFFFDBA74.toInt(), 0xFF93C5FD.toInt(), "cozy_winter")
        "lunar_new_year" -> SleevePalette(0xFF3A111C.toInt(), 0xFF240E2A.toInt(), 0xFF13071E.toInt(), 0.58f, 0xFFFBBF24.toInt(), 0xFFFDA4AF.toInt(), "lunar_new_year")
        "valentines" -> SleevePalette(0xFF381028.toInt(), 0xFF230D2F.toInt(), 0xFF130720.toInt(), 0.56f, 0xFFF9A8D4.toInt(), 0xFFD8B4FE.toInt(), "valentines")
        "carnival" -> SleevePalette(0xFF2D1438.toInt(), 0xFF1B1838.toInt(), 0xFF0F2128.toInt(), 0.52f, 0xFFFDE047.toInt(), 0xFF33FFB0.toInt(), "carnival")
        "celtic_spring" -> SleevePalette(0xFF0D2B22.toInt(), 0xFF131B30.toInt(), 0xFF100920.toInt(), 0.56f, 0xFF6EE7B7.toInt(), 0xFF34D399.toInt(), "celtic_spring")
        "spring" -> SleevePalette(0xFF172A28.toInt(), 0xFF211433.toInt(), 0xFF130822.toInt(), 0.56f, 0xFF6EE7B7.toInt(), 0xFFF9A8D4.toInt(), "spring")
        "summer" -> SleevePalette(0xFF3A1D16.toInt(), 0xFF26122C.toInt(), 0xFF130922.toInt(), 0.56f, 0xFFFDBA74.toInt(), 0xFFFDE047.toInt(), "summer")
        "summer_solstice" -> SleevePalette(0xFF3A2114.toInt(), 0xFF281332.toInt(), 0xFF140822.toInt(), 0.54f, 0xFFFDE047.toInt(), 0xFFF9A8D4.toInt(), "summer_solstice")
        "late_summer_reset" -> SleevePalette(0xFF2F1728.toInt(), 0xFF1D1234.toInt(), 0xFF120820.toInt(), 0.56f, 0xFFF0ABFC.toInt(), 0xFFFB923C.toInt(), "late_summer_reset")
        "autumn" -> SleevePalette(0xFF331914.toInt(), 0xFF221128.toInt(), 0xFF130820.toInt(), 0.56f, 0xFFFBBF24.toInt(), 0xFFFB923C.toInt(), "autumn")
        "halloween" -> SleevePalette(0xFF250E33.toInt(), 0xFF1A0B28.toInt(), 0xFF170D16.toInt(), 0.54f, 0xFFFB923C.toInt(), 0xFFC084FC.toInt(), "halloween")

        // Daily Mixes (9: Core 1..6 + Specialty Musicals / Holiday / Kids)
        "taste_island_core_1" -> SleevePalette(0xFF391254.toInt(), 0xFF21103C.toInt(), 0xFF120822.toInt(), 0.54f, 0xFFF472F4.toInt(), 0xFFD8B4FE.toInt(), "daily_mix_core", "01")
        "taste_island_core_2" -> SleevePalette(0xFF0E3331.toInt(), 0xFF151936.toInt(), 0xFF100820.toInt(), 0.56f, 0xFF33FFB0.toInt(), 0xFF6EE7B7.toInt(), "daily_mix_core", "02")
        "taste_island_core_3" -> SleevePalette(0xFF3D2114.toInt(), 0xFF261230.toInt(), 0xFF130820.toInt(), 0.56f, 0xFFFFD166.toInt(), 0xFFFB923C.toInt(), "daily_mix_core", "03")
        "taste_island_core_4" -> SleevePalette(0xFF112945.toInt(), 0xFF18143A.toInt(), 0xFF100822.toInt(), 0.55f, 0xFF7DD3FC.toInt(), 0xFF38BDF8.toInt(), "daily_mix_core", "04")
        "taste_island_core_5" -> SleevePalette(0xFF3D132B.toInt(), 0xFF230F32.toInt(), 0xFF120820.toInt(), 0.55f, 0xFFFF85A3.toInt(), 0xFFF472B6.toInt(), "daily_mix_core", "05")
        "taste_island_core_6" -> SleevePalette(0xFF26174A.toInt(), 0xFF19123B.toInt(), 0xFF100822.toInt(), 0.55f, 0xFFD8B4FE.toInt(), 0xFFA78BFA.toInt(), "daily_mix_core", "06")
        "taste_island_specialty_musical" -> SleevePalette(0xFF421226.toInt(), 0xFF291130.toInt(), 0xFF140820.toInt(), 0.56f, 0xFFFDE047.toInt(), 0xFFFBBF24.toInt(), "daily_mix_musical")
        "taste_island_specialty_holiday" -> SleevePalette(0xFF143428.toInt(), 0xFF24162E.toInt(), 0xFF130920.toInt(), 0.55f, 0xFFFFD166.toInt(), 0xFF6EE7B7.toInt(), "daily_mix_holiday")
        "taste_island_specialty_kids" -> SleevePalette(0xFF142D42.toInt(), 0xFF1E193E.toInt(), 0xFF130922.toInt(), 0.55f, 0xFF6EE7B7.toInt(), 0xFF7DD3FC.toInt(), "daily_mix_kids")

        // Android Auto Browse Categories
        "triage" -> SleevePalette(0xFF16272B.toInt(), 0xFF24103B.toInt(), 0xFF110720.toInt(), 0.54f, 0xFF33FFB0.toInt(), 0xFFF472F4.toInt(), "triage")
        "starred" -> SleevePalette(0xFF2E1E14.toInt(), 0xFF1E102C.toInt(), 0xFF110720.toInt(), 0.56f, 0xFFFFD166.toInt(), 0xFFFDBA74.toInt(), "starred")
        "offline" -> SleevePalette(0xFF0E2924.toInt(), 0xFF14112C.toInt(), 0xFF0D071B.toInt(), 0.58f, 0xFF33FFB0.toInt(), 0xFF6EE7B7.toInt(), "offline")
        "shuffle" -> SleevePalette(0xFF2A1042.toInt(), 0xFF181134.toInt(), 0xFF0E1B28.toInt(), 0.54f, 0xFFC084FC.toInt(), 0xFF33FFB0.toInt(), "shuffle")
        "mood:upbeat" -> SleevePalette(0xFF381236.toInt(), 0xFF221034.toInt(), 0xFF120820.toInt(), 0.55f, 0xFFF472F4.toInt(), 0xFFFBBF24.toInt(), "mood_upbeat")
        "mood:chill" -> SleevePalette(0xFF0F2436.toInt(), 0xFF161332.toInt(), 0xFF100820.toInt(), 0.56f, 0xFF5EEAD4.toInt(), 0xFF93C5FD.toInt(), "mood_chill")
        else -> SleevePalette(0xFF24103A.toInt(), 0xFF190C2E.toInt(), 0xFF110720.toInt(), 0.56f, 0xFFF472F4.toInt(), 0xFFD8C2F5.toInt(), "curated_mix")
    }

    private val GENRE_PALETTES = listOf(
        SleevePalette(0xFF24103A.toInt(), 0xFF170D2F.toInt(), 0xFF0E081F.toInt(), 0.55f, 0xFFD8B4FE.toInt(), 0xFFA78BFA.toInt(), "genre"),
        SleevePalette(0xFF0E2534.toInt(), 0xFF141432.toInt(), 0xFF0E081F.toInt(), 0.55f, 0xFF5EEAD4.toInt(), 0xFF33FFB0.toInt(), "genre"),
        SleevePalette(0xFF321428.toInt(), 0xFF1F0E30.toInt(), 0xFF110720.toInt(), 0.56f, 0xFFF472B6.toInt(), 0xFFFDA4AF.toInt(), "genre"),
        SleevePalette(0xFF2E1E15.toInt(), 0xFF1E102C.toInt(), 0xFF110820.toInt(), 0.56f, 0xFFFBBF24.toInt(), 0xFFFFD166.toInt(), "genre"),
    )

    private val FALLBACK_PALETTES = listOf(
        SleevePalette(0xFF24103A.toInt(), 0xFF180C2E.toInt(), 0xFF0F051A.toInt(), 0.56f, 0xFFC084FC.toInt(), 0xFF33FFB0.toInt(), "fallback_playlist"),
        SleevePalette(0xFF132234.toInt(), 0xFF190E30.toInt(), 0xFF10061C.toInt(), 0.56f, 0xFF33FFB0.toInt(), 0xFF93C5FD.toInt(), "fallback_playlist"),
        SleevePalette(0xFF2D1233.toInt(), 0xFF1B0C2E.toInt(), 0xFF10061B.toInt(), 0.56f, 0xFFF472F4.toInt(), 0xFFD8B4FE.toInt(), "fallback_playlist"),
        SleevePalette(0xFF2B1B18.toInt(), 0xFF1C0F2A.toInt(), 0xFF11071E.toInt(), 0.58f, 0xFFFFD166.toInt(), 0xFFFDBA74.toInt(), "fallback_playlist"),
    )

    private fun withAlpha(argb: Int, alpha: Int): Int =
        (argb and 0x00FFFFFF) or ((alpha and 0xFF) shl 24)

    /**
     * Atomically writes [bitmap] to [target] via a unique temporary file + rename.
     * Never overwrites [target] in-place so concurrent Binder readers never see a half-written PNG.
     */
    private fun writePngAtomically(bitmap: Bitmap, target: File): File? = runCatching {
        val parent = target.parentFile ?: return@runCatching null
        if (!parent.exists()) parent.mkdirs()
        val tmp = File.createTempFile("sleeve_", ".tmp", parent)
        try {
            FileOutputStream(tmp).use { out ->
                bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                out.flush()
            }
            if (tmp.renameTo(target)) {
                target
            } else {
                tmp.delete()
                target.takeIf { it.exists() && it.isFile && it.length() > 0L }
            }
        } catch (e: Exception) {
            tmp.delete()
            throw e
        }
    }.getOrNull()

    private fun encodeFileKey(raw: String): String {
        val sb = StringBuilder(raw.length + 8)
        for (ch in raw) {
            if (ch in 'a'..'z' || ch in '0'..'9' || ch == '_' || ch == '-') {
                sb.append(ch)
            } else {
                sb.append('_')
                sb.append(ch.code.toString(16))
            }
        }
        val encoded = sb.toString()
        if (encoded.length <= 64) return encoded
        val hashHex = (raw.hashCode() and 0x7FFFFFFF).toString(16)
        return "${encoded.take(55)}_$hashHex"
    }
}
