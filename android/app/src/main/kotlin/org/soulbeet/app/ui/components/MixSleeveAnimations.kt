package org.soulbeet.app.ui.components

import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.PathOperation
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin

/**
 * Reusable scratch buffers for animated Mix Sleeve drawers so per-frame rendering
 * never allocates [Path] objects on the draw path.
 */
internal class MixSleeveAnimScratch {
    val pathA: Path = Path()
    val pathB: Path = Path()
}

internal fun isAnimationAllowed(isActive: Boolean, reducedMotion: Boolean): Boolean =
    isActive && !reducedMotion

/**
 * Maps a [MixMotif] + [MixSleeveLayout] to its virtual coordinate mapper, matching
 * the calibrated desktop/mobile square and wide viewBox specs.
 */
internal fun viewBoxMapperFor(
    motif: MixMotif,
    canvasW: Float,
    canvasH: Float,
    layout: MixSleeveLayout,
): ViewBoxMapper {
    if (layout == MixSleeveLayout.WIDE) {
        val spec = motifViewBoxSpecFor(motif)
        val centerX = spec.scaleMode == ViewBoxScaleMode.STRETCH
        return ViewBoxMapper(
            canvasW = canvasW,
            canvasH = canvasH,
            viewW = spec.width,
            viewH = spec.height,
            mode = spec.scaleMode,
            viewX = 0f,
            viewY = spec.viewY,
            centerHorizontally = centerX,
        )
    }
    return when (motif) {
        MixMotif.RAINY_DAY -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.SLICE, 200f, 0f, true)
        MixMotif.SNOW_DAY -> ViewBoxMapper(canvasW, canvasH, 180f, 180f, ViewBoxScaleMode.SLICE, 154f, 0f, true)
        MixMotif.STORM_NIGHT -> ViewBoxMapper(canvasW, canvasH, 180f, 180f, ViewBoxScaleMode.SLICE, 136f, 0f, true)
        MixMotif.SUNNY_DAY -> ViewBoxMapper(canvasW, canvasH, 180f, 180f, ViewBoxScaleMode.SLICE, 148f, 0f, true)
        MixMotif.DRIVE -> ViewBoxMapper(canvasW, canvasH, 210f, 210f, ViewBoxScaleMode.SLICE, 190f, 10f, true)
        MixMotif.EVENING_UNWIND -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.SLICE, 210f, 0f, true)
        MixMotif.FRIDAY_NIGHT -> ViewBoxMapper(canvasW, canvasH, 184f, 184f, ViewBoxScaleMode.SLICE, 216f, 0f, true)
        MixMotif.MORNING -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 52f, 14f, true)
        MixMotif.FOCUS -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 50f, 0f, true)
        MixMotif.DINNER_GROOVE -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 54f, 2f, true)
        MixMotif.LATE_NIGHT -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 36f, 0f, true)
        MixMotif.SUNDAY_MORNING -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 56f, 0f, true)
        MixMotif.FORGOTTEN_GEMS -> ViewBoxMapper(canvasW, canvasH, 192f, 192f, ViewBoxScaleMode.MEET, 126f, -10f, true)
        MixMotif.FRESH_ARRIVALS -> ViewBoxMapper(canvasW, canvasH, 144f, 144f, ViewBoxScaleMode.MEET, 107f, 17f, true)
        MixMotif.DECADE_80S -> ViewBoxMapper(canvasW, canvasH, 260f, 260f, ViewBoxScaleMode.SLICE, 0f, 0f, true)
        MixMotif.DECADE_90S -> ViewBoxMapper(canvasW, canvasH, 260f, 260f, ViewBoxScaleMode.MEET, 0f, 0f, true)
        MixMotif.DECADE_2000S -> ViewBoxMapper(canvasW, canvasH, 260f, 260f, ViewBoxScaleMode.SLICE, 0f, 0f, true)
        MixMotif.ROLLING_COMFORT -> ViewBoxMapper(canvasW, canvasH, 180f, 180f, ViewBoxScaleMode.MEET, 104f, 4f, true)
        MixMotif.ROLLING_RADAR -> ViewBoxMapper(canvasW, canvasH, 160f, 160f, ViewBoxScaleMode.MEET, 124f, 14f, true)
        MixMotif.ROLLING_DEEP_CUTS -> ViewBoxMapper(canvasW, canvasH, 160f, 160f, ViewBoxScaleMode.MEET, 122f, 14f, true)
        MixMotif.SEASONAL_WINTER_HOLIDAY -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 56f, -18f, true)
        MixMotif.SEASONAL_NEW_YEARS_EVE -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 48f, 0f, true)
        // SLICE in SQUARE so wider-than-tall cards never expose a right-edge vertical ridge seam.
        MixMotif.SEASONAL_COZY_WINTER -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.SLICE, 46f, 0f, true)
        MixMotif.SEASONAL_LUNAR_NEW_YEAR -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 54f, 0f, true)
        MixMotif.SEASONAL_VALENTINES -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 54f, 0f, true)
        MixMotif.SEASONAL_CARNIVAL -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 46f, 10f, true)
        MixMotif.SEASONAL_CELTIC_SPRING -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 54f, 0f, true)
        MixMotif.SEASONAL_SPRING -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 48f, 0f, true)
        MixMotif.SEASONAL_SUMMER -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 54f, -10f, true)
        MixMotif.SEASONAL_SUMMER_SOLSTICE -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 54f, 0f, true)
        MixMotif.SEASONAL_LATE_SUMMER_RESET -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 54f, 6f, true)
        MixMotif.SEASONAL_AUTUMN -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 56f, 2f, true)
        MixMotif.SEASONAL_HALLOWEEN -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 56f, -2f, true)
        MixMotif.FALLBACK -> ViewBoxMapper(canvasW, canvasH, 200f, 200f, ViewBoxScaleMode.MEET, 54f, 0f, true)
    }
}

/**
 * Per-size cached Skia geometry (`Path`, `Path.op` booleans), `PathEffect`s, and `Brush` shaders
 * built once inside `drawWithCache` whenever `(motif, layout, width, height)` changes.
 * Eliminates per-frame native shader and boolean path allocations during 60fps playback.
 */
internal class MixSleeveSizeCache(
    val motif: MixMotif,
    val layout: MixSleeveLayout,
    val width: Float,
    val height: Float,
) {
    val isSquare: Boolean = layout == MixSleeveLayout.SQUARE
    val mapper: ViewBoxMapper = viewBoxMapperFor(motif, width, height, layout)
    val maxDim: Float = maxOf(width, height).coerceAtLeast(1f)

    var ambientGlow: Brush? = null
    var dashEffect: PathEffect? = null

    // Rainy Day
    var unitRainBrush: Brush? = null

    // Storm Night
    var stormDarkVignette: Brush? = null
    var stormFullBoltPath: Path? = null

    // Sunny Day
    var sunnyRayBrush: Brush? = null

    // Drive
    var driveAuroraBrush: Brush? = null

    // Evening Unwind
    var eveningGlowUnitBrush: Brush? = null
    var eveningCrescentPath: Path? = null
    var eveningStarHaloBrush: Brush? = null

    // Friday Night
    var fnStarHaloBrushes: List<Brush> = emptyList()

    // Dinner Groove
    var dinnerPillarBrushes: List<Brush> = emptyList()
    var dinnerPillarClips: List<Path> = emptyList()
    var dinnerSheenUnitBrushes: List<Brush> = emptyList()
    var dinnerFlameHaloBrushes: List<Brush?> = emptyList()
    var dinnerRefBrush: Brush? = null
    var dinnerRippleUnitBrush: Brush? = null

    // Late Night
    var lateNightRibbonBrushes: List<Brush> = emptyList()

    // Sunday Morning
    var sundaySlatPaths: List<Path> = emptyList()
    var sundaySlatBrushes: List<Brush> = emptyList()
    var sundayMoteUnitBrush: Brush? = null

    // Forgotten Gems
    var fgAnnulusPath: Path? = null
    var fgSheenBrush: Brush? = null

    // Decades
    var decade80sWash: Brush? = null
    var decade2000sTriPath: Path? = null
    var decade2000sTriBrush: Brush? = null
    var decadeRestBrush: Brush? = null

    // Rolling Radar / Deep Cuts / Fallback
    var radarBlipHaloBrush: Brush? = null
    var starPath: Path? = null

    // Winter Holiday
    var holidayUnitBokehBrush: Brush? = null
    var holidayVFlareBrush: Brush? = null
    var holidayHFlareBrush: Brush? = null

    // New Year's Eve
    var nyeHorizonBrush: Brush? = null
    var nyeSearchlightBrushes: List<Brush> = emptyList()
    var nyeCoreGoldUnitBrush: Brush? = null
    var nyeCoreMagentaUnitBrush: Brush? = null

    // Cozy Winter
    var cozyAuroraBrushes: List<Brush> = emptyList()
    var cozyLanternBrush: Brush? = null
    var cozyFarFillPath: Path? = null
    var cozyFarFillBrush: Brush? = null
    var cozyFarRimPath: Path? = null
    var cozyFarRimBrush: Brush? = null
    var cozyNearFillPath: Path? = null
    var cozyNearFillBrush: Brush? = null
    var cozyNearRimPath: Path? = null
    var cozyNearRimBrush: Brush? = null

    // Lunar New Year
    var lunarDiscBrush: Brush? = null

    // Valentines
    var valentinesVesicaPath: Path? = null
    var valentinesVesicaBrush: Brush? = null

    // Celtic Spring
    var celticLobePaths: List<Path> = emptyList()

    // Spring
    var springBoughPath: Path? = null
    var springTwigPath: Path? = null
    var springBoughBrush: Brush? = null
    var springLeafPaths: List<Path> = emptyList()
    var springBloomHaloUnitBrush: Brush? = null
    var springBloomPetalUnitBrush: Brush? = null
    var springBloomPetalUnitPath: Path? = null

    // Summer
    var summerSunBrush: Brush? = null

    // Late Summer Reset
    var lateSummerDomeBrush: Brush? = null

    // Autumn
    var autumnBreezePath: Path? = null

    // Halloween
    var halloweenCoronaBrush: Brush? = null

    private fun buildGlow(
        wideCx: Float,
        wideCy: Float,
        radiusFrac: Float,
        squareCy: Float = 0.50f,
        vararg stops: Pair<Float, Color>,
    ): Brush {
        val cx = if (isSquare) width * 0.50f else width * wideCx
        val cy = if (isSquare) height * squareCy else height * wideCy
        return Brush.radialGradient(
            colorStops = stops,
            center = Offset(cx, cy),
            radius = (maxDim * radiusFrac).coerceAtLeast(1f),
        )
    }

    init {
        val m = mapper
        when (motif) {
            MixMotif.RAINY_DAY -> {
                ambientGlow = buildGlow(
                    0.76f, 0.22f, 0.60f, 0.50f,
                    0f to Color(0x3860A5FA),
                    0.60f to Color(0x0F38BDF8),
                    1f to Color.Transparent,
                )
                val unitLen = m.s(RAIN_UNIT_LEN).coerceAtLeast(1f)
                unitRainBrush = Brush.linearGradient(
                    colorStops = arrayOf(
                        0f to Color(0x00BAE6FD),
                        0.55f to Color(0x9993C5FD),
                        1f to Color(0xFFE0F2FE),
                    ),
                    start = Offset.Zero,
                    end = Offset(RAIN_UX * unitLen, RAIN_UY * unitLen),
                )
            }

            MixMotif.SNOW_DAY -> {
                ambientGlow = buildGlow(
                    0.76f, 0.24f, 0.62f, 0.50f,
                    0f to Color(0x38E0F2FE),
                    0.55f to Color(0x127DD3FC),
                    1f to Color.Transparent,
                )
            }

            MixMotif.STORM_NIGHT -> {
                stormDarkVignette = Brush.radialGradient(
                    colorStops = arrayOf(0f to Color(0xBD090514), 1f to Color.Transparent),
                    center = Offset(width * 0.88f, height * 0.08f),
                    radius = (maxDim * 0.48f).coerceAtLeast(1f),
                )
                stormFullBoltPath = Path().also { buildBoltSubpath(it, m, 0f, 1f) }
            }

            MixMotif.SUNNY_DAY -> {
                ambientGlow = buildGlow(
                    0.76f, 0.38f, 0.64f, 0.50f,
                    0f to Color(0x66FDE68A),
                    0.30f to Color(0x38FBBF24),
                    0.65f to Color(0x17FB923C),
                    1f to Color.Transparent,
                )
                val rayLen = m.s(165f).coerceAtLeast(1f)
                sunnyRayBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0.06f to Color(0xFFFEF08A).copy(alpha = 0.18f),
                        0.48f to Color(0xFFFBBF24).copy(alpha = 0.085f),
                        1f to Color.Transparent,
                    ),
                    center = m.pt(238f, 66f),
                    radius = rayLen,
                )
            }

            MixMotif.DRIVE -> {
                ambientGlow = buildGlow(
                    0.78f, 0.48f, 0.55f, 0.50f,
                    0f to Color(0x2400FF9D),
                    0.50f to Color(0x14FF00FF),
                    1f to Color.Transparent,
                )
                driveAuroraBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0x2900FF9D),
                        0.55f to Color(0x14FF00FF),
                        1f to Color.Transparent,
                    ),
                    center = Offset.Zero,
                    radius = m.sw(95f).coerceAtLeast(1f),
                )
            }

            MixMotif.EVENING_UNWIND -> {
                eveningGlowUnitBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0x3DF97316),
                        0.48f to Color(0x17E879F9),
                        1f to Color.Transparent,
                    ),
                    center = Offset.Zero,
                    radius = (maxDim * 0.58f).coerceAtLeast(1f),
                )
                val outer = Path().apply { addOval(Rect(center = m.pt(320f, 84f), radius = m.s(22f))) }
                val cutout = Path().apply { addOval(Rect(center = m.pt(329f, 76f), radius = m.s(19f))) }
                eveningCrescentPath = Path().apply { op(outer, cutout, PathOperation.Difference) }
                eveningStarHaloBrush = Brush.radialGradient(
                    colorStops = arrayOf(0f to Color(0x38FDE68A), 1f to Color.Transparent),
                    center = m.pt(250f, 90.8f),
                    radius = m.s(15f).coerceAtLeast(1f),
                )
            }

            MixMotif.FRIDAY_NIGHT -> {
                ambientGlow = buildGlow(
                    0.84f, 0.32f, 0.60f, 0.50f,
                    0f to Color(0x4DF472F4),
                    0.52f to Color(0x1A38BDF8),
                    1f to Color.Transparent,
                )
                fnStarHaloBrushes = FN_STARS.map { s ->
                    Brush.radialGradient(
                        colorStops = arrayOf(
                            0f to s.color.copy(alpha = 0.24f),
                            1f to Color.Transparent,
                        ),
                        center = m.pt(s.cx, s.cy),
                        radius = m.s(s.rOut * 2.1f).coerceAtLeast(1f),
                    )
                }
            }

            MixMotif.MORNING -> {
                ambientGlow = buildGlow(
                    0.80f, 0.62f, 0.58f, 0.50f,
                    0f to Color(0x47FB923C),
                    0.48f to Color(0x1FFDA4AF),
                    1f to Color.Transparent,
                )
            }

            MixMotif.FOCUS -> {
                ambientGlow = buildGlow(
                    0.78f, 0.50f, 0.56f, 0.50f,
                    0f to Color(0x3D2DD4BF),
                    0.55f to Color(0x1438BDF8),
                    1f to Color.Transparent,
                )
            }

            MixMotif.DINNER_GROOVE -> {
                ambientGlow = buildGlow(
                    0.80f, 0.58f, 0.58f, 0.50f,
                    0f to Color(0x47F59E0B),
                    0.52f to Color(0x1CFB7185),
                    1f to Color.Transparent,
                )
                dinnerPillarBrushes = DG_CANDLES.map { c ->
                    val topY = m.y(c.y)
                    val botY = topY + m.s(c.h)
                    if (c.warm) {
                        Brush.verticalGradient(
                            colorStops = arrayOf(
                                0f to Color.Transparent,
                                0.25f to Color(0xFFFBBF24).copy(alpha = 0.14f * c.a),
                                0.70f to Color(0xFFFDE68A).copy(alpha = 0.36f * c.a),
                                1f to Color(0xFFFB923C).copy(alpha = 0.04f * c.a),
                            ),
                            startY = topY,
                            endY = botY,
                        )
                    } else {
                        Brush.verticalGradient(
                            colorStops = arrayOf(
                                0f to Color.Transparent,
                                0.28f to Color(0xFFFDA4AF).copy(alpha = 0.14f * c.a),
                                0.74f to Color(0xFFFBBF24).copy(alpha = 0.28f * c.a),
                                1f to Color(0xFFF59E0B).copy(alpha = 0.02f * c.a),
                            ),
                            startY = topY,
                            endY = botY,
                        )
                    }
                }
                dinnerPillarClips = DG_CANDLES.map { c ->
                    val tl = m.pt(c.x, c.y)
                    val cr = m.s(c.r)
                    Path().apply {
                        addRoundRect(
                            RoundRect(
                                left = tl.x,
                                top = tl.y,
                                right = tl.x + m.s(c.w),
                                bottom = tl.y + m.s(c.h),
                                cornerRadius = CornerRadius(cr, cr),
                            ),
                        )
                    }
                }
                dinnerSheenUnitBrushes = DG_CANDLES.map { c ->
                    Brush.radialGradient(
                        colorStops = arrayOf(0f to Color(0x42FEF3C7), 1f to Color.Transparent),
                        center = Offset.Zero,
                        radius = m.s(c.w * 1.4f).coerceAtLeast(1f),
                    )
                }
                dinnerFlameHaloBrushes = DG_CANDLES.map { c ->
                    if (c.dotX.isNaN()) {
                        null
                    } else {
                        Brush.radialGradient(
                            colorStops = arrayOf(0f to Color(0x38FEF3C7), 1f to Color.Transparent),
                            center = m.pt(c.dotX, c.dotY),
                            radius = m.s(c.dotR * 4.5f).coerceAtLeast(1f),
                        )
                    }
                }
                dinnerRefBrush = Brush.verticalGradient(
                    colorStops = arrayOf(0f to Color(0x2EFDE68A), 1f to Color.Transparent),
                    startY = m.y(157f),
                    endY = m.y(182f),
                )
                dinnerRippleUnitBrush = Brush.horizontalGradient(
                    colorStops = arrayOf(
                        0f to Color.Transparent,
                        0.5f to Color(0xFFFEF3C7),
                        1f to Color.Transparent,
                    ),
                    startX = 0f,
                    endX = m.s(92f).coerceAtLeast(1f),
                )
            }

            MixMotif.LATE_NIGHT -> {
                ambientGlow = buildGlow(
                    0.78f, 0.48f, 0.58f, 0.50f,
                    0f to Color(0x47A855F7),
                    0.52f to Color(0x1A38BDF8),
                    1f to Color.Transparent,
                )
                val startX = m.x(24f)
                val endX = m.x(232f)
                lateNightRibbonBrushes = LN_RIBBONS.map { rb ->
                    Brush.horizontalGradient(
                        colorStops = arrayOf(
                            0f to Color.Transparent,
                            0.30f to Color(0xFFD8B4FE).copy(alpha = (0.68f * rb.a).coerceIn(0f, 1f)),
                            0.76f to Color(0xFF7DD3FC).copy(alpha = (0.58f * rb.a).coerceIn(0f, 1f)),
                            1f to Color(0xFF38BDF8).copy(alpha = (0.14f * rb.a).coerceIn(0f, 1f)),
                        ),
                        startX = startX,
                        endX = endX,
                    )
                }
            }

            MixMotif.SUNDAY_MORNING -> {
                ambientGlow = buildGlow(
                    0.80f, 0.38f, 0.60f, 0.50f,
                    0f to Color(0x42F59E0B),
                    0.55f to Color(0x1AFED7AA),
                    1f to Color.Transparent,
                )
                sundaySlatPaths = SM_SLATS.map { s ->
                    Path().apply {
                        moveTo(m.x(s.xTop), m.y(0f))
                        lineTo(m.x(s.xTop + s.w), m.y(0f))
                        lineTo(m.x(s.xTop + s.w - 96f), m.y(200f))
                        lineTo(m.x(s.xTop - 96f), m.y(200f))
                        close()
                    }
                }
                sundaySlatBrushes = SM_SLATS.map { s ->
                    Brush.linearGradient(
                        colorStops = arrayOf(
                            0f to Color(0xFFFEF3C7).copy(alpha = (0.34f * s.a).coerceIn(0f, 1f)),
                            0.55f to Color(0xFFFDBA74).copy(alpha = (0.14f * s.a).coerceIn(0f, 1f)),
                            1f to Color.Transparent,
                        ),
                        start = Offset(m.x(s.xTop + s.w * 0.5f), m.y(0f)),
                        end = Offset(m.x(s.xTop - 96f), m.y(200f)),
                    )
                }
                sundayMoteUnitBrush = Brush.radialGradient(
                    colorStops = arrayOf(0f to Color(0xFFFEF3C7), 1f to Color.Transparent),
                    center = Offset.Zero,
                    radius = m.s(SUNDAY_MOTE_BASE_R).coerceAtLeast(1f),
                )
            }

            MixMotif.FORGOTTEN_GEMS -> {
                ambientGlow = buildGlow(
                    0.84f, 0.32f, 0.64f, 0.50f,
                    0f to Color(0x38FFD166),
                    1f to Color.Transparent,
                )
                val center = m.pt(222f, 86f)
                val outerR = m.s(94f).coerceAtLeast(2f)
                val innerR = m.s(11f).coerceAtLeast(1f)
                val outer = Path().apply { addOval(Rect(center = center, radius = outerR)) }
                val inner = Path().apply { addOval(Rect(center = center, radius = innerR)) }
                fgAnnulusPath = Path().apply { op(outer, inner, PathOperation.Difference) }
                val innerStop = (innerR / outerR).coerceIn(0.01f, 0.45f)
                fgSheenBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        innerStop to Color(0x1CFFE8A3),
                        0.58f to Color(0x26FFD166),
                        1f to Color.Transparent,
                    ),
                    center = center,
                    radius = outerR,
                )
            }

            MixMotif.FRESH_ARRIVALS -> {
                ambientGlow = buildGlow(
                    0.80f, 0.32f, 0.64f, 0.50f,
                    0f to Color(0x3800FF9D),
                    1f to Color.Transparent,
                )
            }

            MixMotif.DECADE_80S -> {
                decade80sWash = Brush.linearGradient(
                    colors = listOf(Color(0x38FF00FF), Color(0x2922D3EE)),
                    start = Offset.Zero,
                    end = Offset(width, height),
                )
                val baseA = if (isSquare) 0.22f else 0.20f
                val baseCol = Color(244, 114, 244, (baseA * 255f).roundToInt().coerceIn(0, 255))
                decadeRestBrush = Brush.linearGradient(
                    colorStops = arrayOf(0f to baseCol, 1f to baseCol),
                    start = Offset.Zero,
                    end = Offset(width.coerceAtLeast(1f), 0f),
                )
            }

            MixMotif.DECADE_90S -> {
                val baseA = if (isSquare) 0.22f else 0.20f
                val baseCol = Color(253, 164, 175, (baseA * 255f).roundToInt().coerceIn(0, 255))
                decadeRestBrush = Brush.linearGradient(
                    colorStops = arrayOf(0f to baseCol, 1f to baseCol),
                    start = Offset.Zero,
                    end = Offset(width.coerceAtLeast(1f), 0f),
                )
            }

            MixMotif.DECADE_2000S -> {
                val ax = if (isSquare) 0f else 88f
                val cy = if (isSquare) 260f else 172f
                decade2000sTriPath = Path().apply {
                    moveTo(m.x(ax), m.y(0f))
                    lineTo(m.x(260f), m.y(0f))
                    lineTo(m.x(260f), m.y(cy))
                    close()
                }
                decade2000sTriBrush = Brush.linearGradient(
                    colorStops = arrayOf(
                        0f to Color(0x3D38BDF8),
                        0.52f to Color(0x1FC084FC),
                        1f to Color.Transparent,
                    ),
                    start = m.pt(ax, 0f),
                    end = m.pt(260f, cy),
                )
                val baseA = if (isSquare) 0.22f else 0.20f
                val baseCol = Color(125, 211, 252, (baseA * 255f).roundToInt().coerceIn(0, 255))
                decadeRestBrush = Brush.linearGradient(
                    colorStops = arrayOf(0f to baseCol, 1f to baseCol),
                    start = Offset.Zero,
                    end = Offset(width.coerceAtLeast(1f), 0f),
                )
            }

            MixMotif.ROLLING_COMFORT -> {
                ambientGlow = buildGlow(
                    0.80f, 0.34f, 0.62f, 0.50f,
                    0f to Color(0x3D33FFB0),
                    1f to Color.Transparent,
                )
            }

            MixMotif.ROLLING_RADAR -> {
                ambientGlow = buildGlow(
                    0.78f, 0.34f, 0.62f, 0.50f,
                    0f to Color(0x3DF472F4),
                    0.55f to Color(0x1A33FFB0),
                    1f to Color.Transparent,
                )
                dashEffect = PathEffect.dashPathEffect(floatArrayOf(m.s(18f), m.s(10f)))
                radarBlipHaloBrush = Brush.radialGradient(
                    colorStops = arrayOf(0f to Color(0x6BF472F4), 1f to Color.Transparent),
                    center = m.pt(234f, 74f),
                    radius = m.s(10f).coerceAtLeast(1f),
                )
            }

            MixMotif.ROLLING_DEEP_CUTS -> {
                ambientGlow = buildGlow(
                    0.80f, 0.34f, 0.60f, 0.50f,
                    0f to Color(0x42E879F9),
                    0.55f to Color(0x1A6366F1),
                    1f to Color.Transparent,
                )
                dashEffect = PathEffect.dashPathEffect(floatArrayOf(m.s(6f), m.s(6f)))
                starPath = Path().apply {
                    moveTo(m.x(202f), m.y(64f))
                    quadraticTo(m.x(204f), m.y(92f), m.x(232f), m.y(94f))
                    quadraticTo(m.x(204f), m.y(96f), m.x(202f), m.y(124f))
                    quadraticTo(m.x(200f), m.y(96f), m.x(172f), m.y(94f))
                    quadraticTo(m.x(200f), m.y(92f), m.x(202f), m.y(64f))
                    close()
                }
            }

            MixMotif.FALLBACK -> {
                ambientGlow = buildGlow(
                    0.78f, 0.46f, 0.58f, 0.50f,
                    0f to Color(0x3DF472F4),
                    0.52f to Color(0x1AA855F7),
                    1f to Color.Transparent,
                )
                dashEffect = PathEffect.dashPathEffect(floatArrayOf(m.s(8f), m.s(6f)))
                starPath = Path().apply {
                    moveTo(m.x(154f), m.y(84f))
                    quadraticTo(m.x(155.5f), m.y(98.5f), m.x(170f), m.y(100f))
                    quadraticTo(m.x(155.5f), m.y(101.5f), m.x(154f), m.y(116f))
                    quadraticTo(m.x(152.5f), m.y(101.5f), m.x(138f), m.y(100f))
                    quadraticTo(m.x(152.5f), m.y(98.5f), m.x(154f), m.y(84f))
                    close()
                }
            }

            MixMotif.SEASONAL_WINTER_HOLIDAY -> {
                ambientGlow = buildGlow(
                    0.78f, 0.44f, 0.58f, 0.50f,
                    0f to Color(0x47FFD166),
                    0.52f to Color(0x1C34D399),
                    1f to Color.Transparent,
                )
                holidayUnitBokehBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0x57FEF08A),
                        0.60f to Color(0x1FFFD166),
                        1f to Color.Transparent,
                    ),
                    center = Offset.Zero,
                    radius = m.s(HOLIDAY_BOKEH_UNIT_R).coerceAtLeast(1f),
                )
                holidayVFlareBrush = Brush.verticalGradient(
                    colorStops = arrayOf(0f to Color.Transparent, 0.5f to Color(0xD9FFFBEB), 1f to Color.Transparent),
                    startY = m.y(26f),
                    endY = m.y(138f),
                )
                holidayHFlareBrush = Brush.horizontalGradient(
                    colorStops = arrayOf(0f to Color.Transparent, 0.5f to Color(0xD9FFFBEB), 1f to Color.Transparent),
                    startX = m.x(106f),
                    endX = m.x(206f),
                )
            }

            MixMotif.SEASONAL_NEW_YEARS_EVE -> {
                ambientGlow = buildGlow(
                    0.78f, 0.46f, 0.60f, 0.48f,
                    0f to Color(0x47FDE047),
                    0.48f to Color(0x21F472F4),
                    1f to Color.Transparent,
                )
                nyeHorizonBrush = Brush.verticalGradient(
                    colorStops = arrayOf(0f to Color.Transparent, 1f to Color(0x1AFDE047)),
                    startY = m.y(145f),
                    endY = m.y(200f),
                )
                val beamLen = m.s(210f).coerceAtLeast(1f)
                nyeSearchlightBrushes = listOf(
                    Brush.radialGradient(
                        colorStops = arrayOf(
                            0f to Color(0xFFFDE047).copy(alpha = 0.10f),
                            0.65f to Color(0xFFFDE047).copy(alpha = 0.03f),
                            1f to Color.Transparent,
                        ),
                        center = m.pt(112f, 205f),
                        radius = beamLen,
                    ),
                    Brush.radialGradient(
                        colorStops = arrayOf(
                            0f to Color(0xFFF472F4).copy(alpha = 0.10f),
                            0.65f to Color(0xFFF472F4).copy(alpha = 0.03f),
                            1f to Color.Transparent,
                        ),
                        center = m.pt(204f, 205f),
                        radius = beamLen,
                    ),
                )
                val unitCoreR = m.s(NYE_CORE_UNIT_R).coerceAtLeast(1f)
                nyeCoreGoldUnitBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0xFFFFFBEB),
                        0.45f to Color(0xA6FDE047),
                        1f to Color.Transparent,
                    ),
                    center = Offset.Zero,
                    radius = unitCoreR,
                )
                nyeCoreMagentaUnitBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0xFFFFFBEB),
                        0.45f to Color(0xA6F472F4),
                        1f to Color.Transparent,
                    ),
                    center = Offset.Zero,
                    radius = unitCoreR,
                )
            }

            MixMotif.SEASONAL_COZY_WINTER -> {
                ambientGlow = buildGlow(
                    0.78f, 0.62f, 0.60f, 0.54f,
                    0f to Color(0x47FB923C),
                    0.52f to Color(0x1A93C5FD),
                    1f to Color.Transparent,
                )
                val aStartX = m.x(54f)
                val aEndX = m.x(232f)
                cozyAuroraBrushes = listOf(
                    Brush.horizontalGradient(
                        colorStops = arrayOf(
                            0f to Color.Transparent,
                            0.42f to Color(0x38BAE6FD),
                            0.75f to Color(0x2EFDBA74),
                            1f to Color.Transparent,
                        ),
                        startX = aStartX,
                        endX = aEndX,
                    ),
                    Brush.horizontalGradient(
                        colorStops = arrayOf(
                            0f to Color.Transparent,
                            0.42f to Color(0x29FDBA74),
                            0.75f to Color(0x2493C5FD),
                            1f to Color.Transparent,
                        ),
                        startX = aStartX,
                        endX = aEndX,
                    ),
                )
                cozyLanternBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0x75FEEBC8),
                        0.45f to Color(0x38FB923C),
                        1f to Color.Transparent,
                    ),
                    center = m.pt(158f, 116f),
                    radius = m.s(38f).coerceAtLeast(1f),
                )
                cozyFarFillPath = Path().apply {
                    moveTo(m.x(36f), m.y(200f))
                    lineTo(m.x(36f), m.y(142f))
                    cubicTo(m.x(88f), m.y(118f), m.x(132f), m.y(142f), m.x(178f), m.y(116f))
                    cubicTo(m.x(204f), m.y(102f), m.x(226f), m.y(114f), m.x(264f), m.y(130f))
                    lineTo(m.x(264f), m.y(200f))
                    close()
                }
                cozyFarFillBrush = Brush.linearGradient(
                    colorStops = arrayOf(
                        0f to Color.Transparent,
                        0.38f to Color(0x1FFDBA74),
                        0.85f to Color(0x29FDBA74),
                        1f to Color(0x00FDBA74),
                    ),
                    start = m.pt(36f, 140f),
                    end = m.pt(264f, 126f),
                )
                cozyFarRimPath = Path().apply {
                    moveTo(m.x(36f), m.y(142f))
                    cubicTo(m.x(88f), m.y(118f), m.x(132f), m.y(142f), m.x(178f), m.y(116f))
                    cubicTo(m.x(204f), m.y(102f), m.x(226f), m.y(114f), m.x(264f), m.y(130f))
                }
                cozyFarRimBrush = Brush.horizontalGradient(
                    colorStops = arrayOf(
                        0f to Color.Transparent,
                        0.35f to Color(0x57FED7AA),
                        0.86f to Color(0x5CFED7AA),
                        1f to Color.Transparent,
                    ),
                    startX = m.x(36f),
                    endX = m.x(264f),
                )
                cozyNearFillPath = Path().apply {
                    moveTo(m.x(30f), m.y(200f))
                    lineTo(m.x(30f), m.y(164f))
                    cubicTo(m.x(92f), m.y(144f), m.x(140f), m.y(134f), m.x(184f), m.y(152f))
                    cubicTo(m.x(210f), m.y(162f), m.x(232f), m.y(152f), m.x(264f), m.y(146f))
                    lineTo(m.x(264f), m.y(200f))
                    close()
                }
                cozyNearFillBrush = Brush.horizontalGradient(
                    colorStops = arrayOf(
                        0f to Color(0x00140C24),
                        0.32f to Color(0x9E160E28),
                        0.85f to Color(0xD1120A22),
                        1f to Color(0x00120A22),
                    ),
                    startX = m.x(30f),
                    endX = m.x(264f),
                )
                cozyNearRimPath = Path().apply {
                    moveTo(m.x(30f), m.y(164f))
                    cubicTo(m.x(92f), m.y(144f), m.x(140f), m.y(134f), m.x(184f), m.y(152f))
                    cubicTo(m.x(210f), m.y(162f), m.x(232f), m.y(152f), m.x(264f), m.y(146f))
                }
                cozyNearRimBrush = Brush.horizontalGradient(
                    colorStops = arrayOf(
                        0f to Color.Transparent,
                        0.34f to Color(0x47BAE6FD),
                        0.86f to Color(0x4DBAE6FD),
                        1f to Color.Transparent,
                    ),
                    startX = m.x(30f),
                    endX = m.x(264f),
                )
            }

            MixMotif.SEASONAL_LUNAR_NEW_YEAR -> {
                ambientGlow = buildGlow(
                    0.78f, 0.50f, 0.58f, 0.50f,
                    0f to Color(0x47FB7185),
                    0.52f to Color(0x24FBBF24),
                    1f to Color.Transparent,
                )
                val c = m.pt(154f, 100f)
                lunarDiscBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0x6BFDE68A),
                        0.72f to Color(0x29FBBF24),
                        1f to Color(0x0AFB7185),
                    ),
                    center = c,
                    radius = m.s(34f).coerceAtLeast(1f),
                )
            }

            MixMotif.SEASONAL_VALENTINES -> {
                ambientGlow = buildGlow(
                    0.78f, 0.50f, 0.56f, 0.50f,
                    0f to Color(0x42F472B6),
                    0.54f to Color(0x1AC084FC),
                    1f to Color.Transparent,
                )
                val lx = m.x(136f)
                val rx = m.x(172f)
                val cy = m.y(100f)
                val rad = m.s(38f)
                val circleL = Path().apply { addOval(Rect(center = Offset(lx, cy), radius = rad)) }
                val circleR = Path().apply { addOval(Rect(center = Offset(rx, cy), radius = rad)) }
                valentinesVesicaPath = Path().apply { op(circleL, circleR, PathOperation.Intersect) }
                valentinesVesicaBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0x57FBCFE8),
                        0.55f to Color(0x2EF472B6),
                        1f to Color(0x0AC084FC),
                    ),
                    center = Offset(m.x(154f), cy),
                    radius = m.s(36f).coerceAtLeast(1f),
                )
            }

            MixMotif.SEASONAL_CARNIVAL -> {
                ambientGlow = buildGlow(
                    0.80f, 0.46f, 0.58f, 0.50f,
                    0f to Color(0x3DFDE047),
                    0.48f to Color(0x1F33FFB0),
                    1f to Color.Transparent,
                )
            }

            MixMotif.SEASONAL_CELTIC_SPRING -> {
                ambientGlow = buildGlow(
                    0.78f, 0.50f, 0.56f, 0.50f,
                    0f to Color(0x4234D399),
                    0.55f to Color(0x1410B981),
                    1f to Color.Transparent,
                )
                celticLobePaths = List(3) { k ->
                    val sA = TRIQ_SEGS[k * 2]
                    val sB = TRIQ_SEGS[k * 2 + 1]
                    Path().apply {
                        moveTo(m.x(sA[0]), m.y(sA[1]))
                        quadraticTo(m.x(sA[2]), m.y(sA[3]), m.x(sA[4]), m.y(sA[5]))
                        quadraticTo(m.x(sB[2]), m.y(sB[3]), m.x(sB[4]), m.y(sB[5]))
                        close()
                    }
                }
            }

            MixMotif.SEASONAL_SPRING -> {
                ambientGlow = buildGlow(
                    0.78f, 0.46f, 0.60f, 0.48f,
                    0f to Color(0x386EE7B7),
                    0.50f to Color(0x24F9A8D4),
                    1f to Color.Transparent,
                )
                springBoughBrush = Brush.linearGradient(
                    colorStops = arrayOf(
                        0f to Color(0x6B6EE7B7),
                        0.75f to Color(0x47A7F3D0),
                        1f to Color.Transparent,
                    ),
                    start = m.pt(242f, 16f),
                    end = m.pt(106f, 132f),
                )
                springBoughPath = Path().apply {
                    moveTo(m.x(244f), m.y(22f))
                    cubicTo(m.x(204f), m.y(52f), m.x(174f), m.y(82f), m.x(112f), m.y(126f))
                }
                springTwigPath = Path().apply {
                    moveTo(m.x(194f), m.y(62f))
                    quadraticTo(m.x(202f), m.y(96f), m.x(210f), m.y(122f))
                }
                springLeafPaths = SPRING_LEAF_SPECS.map { spec ->
                    val s = m.s(spec[3])
                    Path().apply {
                        moveTo(0f, 0f)
                        quadraticTo(8f * s, -10f * s, 0f, -24f * s)
                        quadraticTo(-8f * s, -10f * s, 0f, 0f)
                        close()
                    }
                }
                val unitS = m.s(1f).coerceAtLeast(0.5f)
                springBloomHaloUnitBrush = Brush.radialGradient(
                    colorStops = arrayOf(0f to Color(0x2EFBCFE8), 1f to Color.Transparent),
                    center = Offset.Zero,
                    radius = (26f * unitS).coerceAtLeast(1f),
                )
                springBloomPetalUnitBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color(0x52FDF2F8),
                        0.65f to Color(0x2EF9A8D4),
                        1f to Color(0x0AF9A8D4),
                    ),
                    center = Offset(0f, -10f * unitS),
                    radius = (16f * unitS).coerceAtLeast(1f),
                )
                springBloomPetalUnitPath = Path().apply {
                    moveTo(0f, -2.5f * unitS)
                    cubicTo(-8.5f * unitS, -8f * unitS, -9.5f * unitS, -18f * unitS, -2.2f * unitS, -20.5f * unitS)
                    lineTo(0f, -18.2f * unitS)
                    lineTo(2.2f * unitS, -20.5f * unitS)
                    cubicTo(9.5f * unitS, -18f * unitS, 8.5f * unitS, -8f * unitS, 0f, -2.5f * unitS)
                    close()
                }
            }

            MixMotif.SEASONAL_SUMMER -> {
                ambientGlow = buildGlow(
                    0.78f, 0.44f, 0.58f, 0.50f,
                    0f to Color(0x4DFB923C),
                    0.50f to Color(0x1FFDE047),
                    1f to Color.Transparent,
                )
                summerSunBrush = Brush.verticalGradient(
                    colorStops = arrayOf(
                        0f to Color(0x85FEF08A),
                        0.65f to Color(0x3DFB923C),
                        1f to Color(0x0FF472B6),
                    ),
                    startY = m.y(48f),
                    endY = m.y(116f),
                )
            }

            MixMotif.SEASONAL_SUMMER_SOLSTICE -> {
                ambientGlow = buildGlow(
                    0.78f, 0.48f, 0.58f, 0.50f,
                    0f to Color(0x47FDE047),
                    0.48f to Color(0x1FF472B6),
                    1f to Color.Transparent,
                )
                dashEffect = PathEffect.dashPathEffect(floatArrayOf(m.s(1.8f), m.s(10.76f)))
            }

            MixMotif.SEASONAL_LATE_SUMMER_RESET -> {
                ambientGlow = buildGlow(
                    0.78f, 0.48f, 0.56f, 0.50f,
                    0f to Color(0x42F0ABFC),
                    0.50f to Color(0x1FFB923C),
                    1f to Color.Transparent,
                )
                dashEffect = PathEffect.dashPathEffect(floatArrayOf(m.s(4f), m.s(5f)))
                lateSummerDomeBrush = Brush.verticalGradient(
                    colorStops = arrayOf(0f to Color(0x61F0ABFC), 1f to Color(0x24FB923C)),
                    startY = m.y(70f),
                    endY = m.y(106f),
                )
            }

            MixMotif.SEASONAL_AUTUMN -> {
                ambientGlow = buildGlow(
                    0.78f, 0.48f, 0.58f, 0.50f,
                    0f to Color(0x42F59E0B),
                    0.52f to Color(0x1AEA580C),
                    1f to Color.Transparent,
                )
                autumnBreezePath = Path().apply {
                    moveTo(m.x(48f), m.y(156f))
                    quadraticTo(m.x(132f), m.y(126f), m.x(226f), m.y(62f))
                }
            }

            MixMotif.SEASONAL_HALLOWEEN -> {
                ambientGlow = buildGlow(
                    0.78f, 0.48f, 0.56f, 0.50f,
                    0f to Color(0x47F97316),
                    0.52f to Color(0x24A855F7),
                    1f to Color.Transparent,
                )
                val c = m.pt(156f, 98f)
                halloweenCoronaBrush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0.464f to Color(0x99FB923C),
                        0.705f to Color(0x42F97316),
                        1f to Color.Transparent,
                    ),
                    center = c,
                    radius = m.s(56f).coerceAtLeast(1f),
                )
            }
        }
    }
}

/**
 * Dispatches the locked animated canvas drawer for every [MixMotif] enum value using
 * a pre-built [MixSleeveSizeCache] (zero per-frame `Path.op`, `PathEffect`, or hot-loop shaders).
 */
internal fun DrawScope.drawAnimatedMixMotif(
    cache: MixSleeveSizeCache,
    elapsedMs: Long,
    scratch: MixSleeveAnimScratch,
) {
    if (size.width <= 0f || size.height <= 0f) return
    val t = (elapsedMs.coerceAtLeast(0L) / 1000.0).toFloat()

    when (cache.motif) {
        // Weather (4)
        MixMotif.RAINY_DAY -> drawAnimRainyDay(cache, t)
        MixMotif.SNOW_DAY -> drawAnimSnowDay(cache, t, scratch)
        MixMotif.STORM_NIGHT -> drawAnimStormNight(cache, t, scratch)
        MixMotif.SUNNY_DAY -> drawAnimSunnyDay(cache, t, scratch)

        // Moments & Weekdays (8)
        MixMotif.DRIVE -> drawAnimDrive(cache, t)
        MixMotif.EVENING_UNWIND -> drawAnimEveningUnwind(cache, t, scratch)
        MixMotif.FRIDAY_NIGHT -> drawAnimFridayNight(cache, t, scratch)
        MixMotif.MORNING -> drawAnimMorning(cache, t)
        MixMotif.FOCUS -> drawAnimFocus(cache, t)
        MixMotif.DINNER_GROOVE -> drawAnimDinnerGroove(cache, t)
        MixMotif.LATE_NIGHT -> drawAnimLateNight(cache, t, scratch)
        MixMotif.SUNDAY_MORNING -> drawAnimSundayMorning(cache, t)

        // Collection & Decades (5)
        MixMotif.FORGOTTEN_GEMS -> drawAnimForgottenGems(cache, t)
        MixMotif.FRESH_ARRIVALS -> drawAnimFreshArrivals(cache, t)
        MixMotif.DECADE_80S -> drawAnimDecade80s(cache)
        MixMotif.DECADE_90S -> drawAnimDecade90s(cache)
        MixMotif.DECADE_2000S -> drawAnimDecade2000s(cache)

        // Rolling (3)
        MixMotif.ROLLING_COMFORT -> drawAnimRollingComfort(cache, t, scratch)
        MixMotif.ROLLING_RADAR -> drawAnimRollingRadar(cache, t)
        MixMotif.ROLLING_DEEP_CUTS -> drawAnimRollingDeepCuts(cache, t)

        // Seasonals (13)
        MixMotif.SEASONAL_WINTER_HOLIDAY -> drawAnimWinterHoliday(cache, t)
        MixMotif.SEASONAL_NEW_YEARS_EVE -> drawAnimNewYearsEve(cache, t, scratch)
        MixMotif.SEASONAL_COZY_WINTER -> drawAnimCozyWinter(cache, t, scratch)
        MixMotif.SEASONAL_LUNAR_NEW_YEAR -> drawAnimLunarNewYear(cache, t)
        MixMotif.SEASONAL_VALENTINES -> drawAnimValentines(cache, t)
        MixMotif.SEASONAL_CARNIVAL -> drawAnimCarnival(cache, t, scratch)
        MixMotif.SEASONAL_CELTIC_SPRING -> drawAnimCelticSpring(cache, t)
        MixMotif.SEASONAL_SPRING -> drawAnimSpring(cache, t, scratch)
        MixMotif.SEASONAL_SUMMER -> drawAnimSummer(cache, t)
        MixMotif.SEASONAL_SUMMER_SOLSTICE -> drawAnimSummerSolstice(cache, t)
        MixMotif.SEASONAL_LATE_SUMMER_RESET -> drawAnimLateSummerReset(cache, t)
        MixMotif.SEASONAL_AUTUMN -> drawAnimAutumn(cache, t, scratch)
        MixMotif.SEASONAL_HALLOWEEN -> drawAnimHalloween(cache, t)

        // Fallback (1)
        MixMotif.FALLBACK -> drawAnimFallback(cache, t)
    }
}

/**
 * Convenience overload for unit tests that want to render a single frame without manually
 * managing a [MixSleeveSizeCache].
 */
internal fun DrawScope.drawAnimatedMixMotif(
    motif: MixMotif,
    layout: MixSleeveLayout,
    elapsedMs: Long,
    scratch: MixSleeveAnimScratch,
) {
    val cache = MixSleeveSizeCache(motif, layout, size.width, size.height)
    drawAnimatedMixMotif(cache, elapsedMs, scratch)
}

/**
 * Computes the seamless diagonal RGB+alpha foil sweep brush for 80s, 90s, and 2000s
 * watermarks with zero boundary pop. Coordinates are offset by [textTopLeft] so the
 * brush sweeps accurately in the text's local draw space.
 */
internal fun buildDecadeFoilBrush(
    motif: MixMotif,
    canvasW: Float,
    canvasH: Float,
    textTopLeft: Offset,
    isSquare: Boolean,
    elapsedMs: Long,
    restBrush: Brush? = null,
): Brush {
    val baseA = if (isSquare) 0.22f else 0.20f
    val t = (elapsedMs.coerceAtLeast(0L) / 1000.0).toFloat()
    return when (motif) {
        MixMotif.DECADE_80S -> makeSeamlessFoilBrush(
            canvasW = canvasW,
            canvasH = canvasH,
            textTopLeft = textTopLeft,
            baseR = 244, baseG = 114, baseB = 244,
            baseA = baseA,
            brightR = 186, brightG = 230, brightB = 253,
            boostA = 0.48f - baseA,
            t = t,
            period = 8.5f,
            restBrush = restBrush,
        )
        MixMotif.DECADE_90S -> makeSeamlessFoilBrush(
            canvasW = canvasW,
            canvasH = canvasH,
            textTopLeft = textTopLeft,
            baseR = 253, baseG = 164, baseB = 175,
            baseA = baseA,
            brightR = 255, brightG = 241, brightB = 242,
            boostA = 0.28f,
            t = t,
            period = 7.8f,
            restBrush = restBrush,
        )
        MixMotif.DECADE_2000S -> makeSeamlessFoilBrush(
            canvasW = canvasW,
            canvasH = canvasH,
            textTopLeft = textTopLeft,
            baseR = 125, baseG = 211, baseB = 252,
            baseA = baseA,
            brightR = 240, brightG = 249, brightB = 255,
            boostA = 0.32f,
            t = t,
            period = 7.8f,
            restBrush = restBrush,
        )
        else -> SolidColor(Color.Transparent)
    }
}

private fun makeSeamlessFoilBrush(
    canvasW: Float,
    canvasH: Float,
    textTopLeft: Offset,
    baseR: Int,
    baseG: Int,
    baseB: Int,
    baseA: Float,
    brightR: Int,
    brightG: Int,
    brightB: Int,
    boostA: Float,
    t: Float,
    period: Float,
    restBrush: Brush? = null,
): Brush {
    val baseColor = Color(baseR, baseG, baseB, (baseA * 255f).roundToInt().coerceIn(0, 255))
    val cyc = fract(t / period)
    val activeFrac = 0.62f
    val u = if (cyc < activeFrac) cyc / activeFrac else 0f
    val env = if (cyc < activeFrac) {
        smoothstep(0.0f, 0.14f, u) * (1f - smoothstep(0.86f, 1.0f, u))
    } else {
        0f
    }

    // Always return a linearGradient (never alternating SolidColor <-> ShaderBrush) so
    // AndroidTextPaint never retains stale SolidColor alpha across shader transitions.
    if (env <= 0.001f) {
        return restBrush ?: Brush.linearGradient(
            colorStops = arrayOf(0f to baseColor, 1f to baseColor),
            start = Offset.Zero,
            end = Offset(canvasW.coerceAtLeast(1f), 0f),
        )
    }

    val r = (baseR + (brightR - baseR) * env).roundToInt().coerceIn(0, 255)
    val g = (baseG + (brightG - baseG) * env).roundToInt().coerceIn(0, 255)
    val b = (baseB + (brightB - baseB) * env).roundToInt().coerceIn(0, 255)
    val a = ((baseA + boostA * env).coerceIn(0f, 1f) * 255f).roundToInt()
    val midColor = Color(r, g, b, a)

    val cx = (-0.35f + u * 1.95f) * canvasW
    val hw = (0.24f * canvasW).coerceAtLeast(1f)
    return Brush.linearGradient(
        colorStops = arrayOf(
            0f to baseColor,
            0.5f to midColor,
            1f to baseColor,
        ),
        start = Offset(cx - hw - textTopLeft.x, -textTopLeft.y),
        end = Offset(cx + hw - textTopLeft.x, canvasH * 0.45f - textTopLeft.y),
    )
}

// =========================================================================
// MATH & SHARED DRAW HELPERS
// =========================================================================

private const val TWO_PI = (PI * 2.0).toFloat()
private const val RAD_TO_DEG = (180.0 / PI).toFloat()
private const val RAIN_UNIT_LEN = 60f
private const val SUNDAY_MOTE_BASE_R = 2.4f
private const val HOLIDAY_BOKEH_UNIT_R = 20f
private const val NYE_CORE_UNIT_R = 30f

private fun clamp01(v: Float): Float = v.coerceIn(0f, 1f)

private fun fract(v: Float): Float = v - floor(v)

private fun smoothstep(a: Float, b: Float, x: Float): Float {
    val t = clamp01((x - a) / (b - a))
    return t * t * (3f - 2f * t)
}

private fun radToDeg(rad: Float): Float = rad * RAD_TO_DEG

/**
 * Keeps decorative strokes proportional on compact 44dp playlist tiles while preserving full
 * stroke weight on wide cards and hero sheets.
 */
private fun scaledStroke(px: Float, minPx: Float = 0.45f): Float = maxOf(minPx, px)

private fun DrawScope.drawStar4Into(
    path: Path,
    m: ViewBoxMapper,
    cx: Float,
    cy: Float,
    rOut: Float,
    rIn: Float,
    color: Color,
) {
    path.rewind()
    path.moveTo(m.x(cx), m.y(cy - rOut))
    path.lineTo(m.x(cx + rIn), m.y(cy - rIn))
    path.lineTo(m.x(cx + rOut), m.y(cy))
    path.lineTo(m.x(cx + rIn), m.y(cy + rIn))
    path.lineTo(m.x(cx), m.y(cy + rOut))
    path.lineTo(m.x(cx - rIn), m.y(cy + rIn))
    path.lineTo(m.x(cx - rOut), m.y(cy))
    path.lineTo(m.x(cx - rIn), m.y(cy - rIn))
    path.close()
    drawPath(path = path, color = color)
}

private fun DrawScope.drawDiamondInto(
    path: Path,
    m: ViewBoxMapper,
    cx: Float,
    cy: Float,
    rx: Float,
    ry: Float,
    color: Color,
) {
    path.rewind()
    path.moveTo(m.x(cx), m.y(cy - ry))
    path.lineTo(m.x(cx + rx), m.y(cy))
    path.lineTo(m.x(cx), m.y(cy + ry))
    path.lineTo(m.x(cx - rx), m.y(cy))
    path.close()
    drawPath(path = path, color = color)
}

// =========================================================================
// WEATHER (4)
// =========================================================================

private const val RAIN_UX = -0.324f
private const val RAIN_UY = 0.946f

private class RainStreakSpec(
    val x0: Float,
    val len: Float,
    val w: Float,
    val a: Float,
    val spd: Float,
    val ph: Float,
)

private class RainImpactSpec(
    val landX: Float,
    val landY: Float,
    val period: Float,
    val ph: Float,
    val w: Float,
    val a: Float,
    val len: Float,
    val maxR: Float,
    val rippleA: Float,
)

private val ANIM_RAIN_FAR = arrayOf(
    RainStreakSpec(234f, 38f, 0.78f, 0.23f, 0.13f, 0.12f),
    RainStreakSpec(268f, 44f, 0.85f, 0.26f, 0.15f, 0.34f),
    RainStreakSpec(306f, 36f, 0.72f, 0.22f, 0.14f, 0.56f),
    RainStreakSpec(344f, 42f, 0.80f, 0.25f, 0.16f, 0.76f),
    RainStreakSpec(386f, 40f, 0.78f, 0.23f, 0.13f, 0.42f),
)

private val ANIM_RAIN_MID = arrayOf(
    RainStreakSpec(254f, 50f, 1.00f, 0.34f, 0.19f, 0.18f),
    RainStreakSpec(296f, 56f, 1.08f, 0.38f, 0.20f, 0.44f),
    RainStreakSpec(338f, 52f, 1.00f, 0.34f, 0.18f, 0.68f),
    RainStreakSpec(374f, 58f, 1.08f, 0.37f, 0.21f, 0.84f),
)

private val ANIM_RAIN_IMPACTS = arrayOf(
    RainImpactSpec(322f, 166f, 3.8f, 0.64f, 1.45f, 0.54f, 62f, 38f, 0.36f),
    RainImpactSpec(288f, 176f, 4.3f, 0.16f, 1.15f, 0.46f, 54f, 28f, 0.30f),
    RainImpactSpec(356f, 171f, 4.0f, 0.35f, 1.30f, 0.50f, 58f, 32f, 0.32f),
    RainImpactSpec(256f, 178f, 4.7f, 0.48f, 1.00f, 0.44f, 48f, 24f, 0.26f),
    RainImpactSpec(378f, 174f, 4.2f, 0.24f, 1.20f, 0.48f, 56f, 30f, 0.28f),
    RainImpactSpec(322f, 172f, 4.5f, 0.76f, 1.10f, 0.45f, 50f, 42f, 0.36f),
)

private fun DrawScope.drawCachedRainLine(
    m: ViewBoxMapper,
    unitBrush: Brush,
    x1: Float,
    y1: Float,
    len: Float,
    w: Float,
    alpha: Float,
) {
    if (alpha <= 0.004f || len <= 0f) return
    val sf = len / RAIN_UNIT_LEN
    val unitPx = m.s(RAIN_UNIT_LEN)
    translate(left = m.x(x1), top = m.y(y1)) {
        scale(scaleX = sf, scaleY = sf, pivot = Offset.Zero) {
            drawLine(
                brush = unitBrush,
                start = Offset.Zero,
                end = Offset(RAIN_UX * unitPx, RAIN_UY * unitPx),
                strokeWidth = scaledStroke(m.s(w), 0.45f) / sf,
                cap = StrokeCap.Round,
                alpha = alpha.coerceIn(0f, 1f),
            )
        }
    }
}

// 1. Rainy Day: Refined Option C (Rain-to-Puddle Impact, NO static puddle circle, 3 depth layers)
private fun DrawScope.drawAnimRainyDay(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val rainBrush = cache.unitRainBrush ?: return

    for (layer in arrayOf(ANIM_RAIN_FAR, ANIM_RAIN_MID)) {
        for (s in layer) {
            val u = fract(s.ph + t * s.spd)
            val travel = u * 255f - 50f
            val x1 = s.x0 + 24f + RAIN_UX * travel
            val y1 = -16f + RAIN_UY * travel
            val env = sin(u * PI).toFloat().coerceAtLeast(0f).pow(0.7f)
            drawCachedRainLine(m, rainBrush, x1, y1, s.len, s.w, s.a * env)
        }
    }

    val hitU = 0.56f
    for (d in ANIM_RAIN_IMPACTS) {
        val u = fract(t / d.period + d.ph)
        if (u < hitU) {
            val fallT = u / hitU
            val distRem = (1f - fallT) * 215f
            val tipX = d.landX - RAIN_UX * distRem
            val tipY = d.landY - RAIN_UY * distRem
            val tailX = tipX - RAIN_UX * d.len
            val tailY = tipY - RAIN_UY * d.len
            val fadeIn = smoothstep(0f, 0.20f, fallT)
            val fadeHit = 1f - smoothstep(0.90f, 1.0f, fallT) * 0.35f
            drawCachedRainLine(m, rainBrush, tailX, tailY, d.len, d.w, d.a * fadeIn * fadeHit)
        } else {
            val rU = (u - hitU) / (1f - hitU)
            val eased = rU.pow(0.62f)
            val rx = 2.0f + d.maxR * eased
            val ry = rx * 0.16f
            val alpha = d.rippleA * smoothstep(0f, 0.08f, rU) * (1f - rU).pow(1.85f)
            if (alpha > 0.004f) {
                val rxs = m.s(rx)
                val rys = m.s(ry)
                drawOval(
                    color = Color(0xFFBAE6FD).copy(alpha = alpha.coerceIn(0f, 1f)),
                    topLeft = Offset(m.x(d.landX) - rxs, m.y(d.landY) - rys),
                    size = Size(rxs * 2f, rys * 2f),
                    style = Stroke(width = scaledStroke(m.s(0.95f - 0.30f * rU), 0.45f)),
                )
            }
        }
    }
}

private class SnowCrystalSpec(
    val x0: Float,
    val y0: Float,
    val scale: Float,
    val alpha: Float,
    val arm: Float,
    val sw: Float,
    val hasV: Boolean,
    val rotSpd: Float,
    val spd: Float,
    val swFreq: Float,
    val swAmp: Float,
)

private class SnowDotSpec(
    val x0: Float,
    val y0: Float,
    val r: Float,
    val a: Float,
    val spd: Float,
    val swFreq: Float,
    val swAmp: Float,
)

private val ANIM_SNOW_CRYSTALS = arrayOf(
    SnowCrystalSpec(238f, 78f, 0.95f, 0.42f, 14f, 1.20f, true, 0.095f, 8.2f, 0.32f, 5.5f),
    SnowCrystalSpec(278f, 132f, 0.68f, 0.34f, 13f, 1.30f, false, -0.075f, 6.8f, 0.28f, 5.0f),
    SnowCrystalSpec(206f, 142f, 0.45f, 0.26f, 12f, 1.40f, false, 0.065f, 5.8f, 0.35f, 4.5f),
)

private val ANIM_SNOW_DOTS = arrayOf(
    SnowDotSpec(212f, 48f, 2.2f, 0.40f, 9.2f, 0.38f, 6f),
    SnowDotSpec(268f, 46f, 1.6f, 0.34f, 7.4f, 0.33f, 5f),
    SnowDotSpec(294f, 86f, 2.6f, 0.28f, 10.4f, 0.29f, 7f),
    SnowDotSpec(246f, 114f, 1.8f, 0.32f, 8.0f, 0.42f, 5f),
    SnowDotSpec(256f, 162f, 2.3f, 0.24f, 10.8f, 0.31f, 6f),
    SnowDotSpec(192f, 94f, 1.5f, 0.24f, 6.8f, 0.45f, 4f),
)

// 2. Snow Day: Refined Option C (Sparser Buoyant Winter Breeze)
private fun DrawScope.drawAnimSnowDay(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }

    val minX = if (cache.isSquare) 148f else 162f
    val spanX = 195f
    val spanY = 230f

    for (c in ANIM_SNOW_CRYSTALS) {
        val u = fract((c.y0 + t * c.spd) / spanY)
        val y = u * spanY - 24f
        val rawX = c.x0 - t * c.spd * 0.36f + sin(t * c.swFreq) * c.swAmp
        val x = minX + fract((rawX - minX) / spanX) * spanX
        if (y > -20f && y < 200f) {
            val envY = smoothstep(-16f, 22f, y) * (1f - smoothstep(154f, 194f, y))
            val envX = smoothstep(minX, minX + 22f, x) * (1f - smoothstep(minX + spanX - 22f, minX + spanX, x))
            val alpha = c.alpha * envY * envX
            if (alpha > 0.004f) {
                val sc = m.s(c.scale)
                val color = Color(0xFFE0F2FE).copy(alpha = alpha.coerceIn(0f, 1f))
                val dx = c.arm * 0.866f * sc
                val dy = c.arm * 0.5f * sc
                val armS = c.arm * sc
                val lineW = scaledStroke(c.sw * sc, 0.45f)
                translate(left = m.x(x), top = m.y(y)) {
                    rotate(degrees = radToDeg(t * c.rotSpd), pivot = Offset.Zero) {
                        drawLine(color, Offset(0f, -armS), Offset(0f, armS), strokeWidth = lineW, cap = StrokeCap.Round)
                        drawLine(color, Offset(-dx, -dy), Offset(dx, dy), strokeWidth = lineW, cap = StrokeCap.Round)
                        drawLine(color, Offset(-dx, dy), Offset(dx, -dy), strokeWidth = lineW, cap = StrokeCap.Round)
                        if (c.hasV) {
                            val chev = scratch.pathA
                            chev.rewind()
                            chev.moveTo(-3f * sc, -10f * sc)
                            chev.lineTo(0f, -7f * sc)
                            chev.lineTo(3f * sc, -10f * sc)
                            chev.moveTo(-3f * sc, 10f * sc)
                            chev.lineTo(0f, 7f * sc)
                            chev.lineTo(3f * sc, 10f * sc)
                            drawPath(
                                path = chev,
                                color = color,
                                style = Stroke(width = scaledStroke(0.95f * sc, 0.40f), cap = StrokeCap.Round, join = StrokeJoin.Round),
                            )
                        }
                    }
                }
            }
        }
    }

    for (d in ANIM_SNOW_DOTS) {
        val u = fract((d.y0 + t * d.spd) / 224f)
        val y = u * 224f - 18f
        val rawX = d.x0 - t * d.spd * 0.34f + sin(t * d.swFreq) * d.swAmp
        val x = minX + fract((rawX - minX) / spanX) * spanX
        if (y > -10f && y < 192f) {
            val envY = smoothstep(-8f, 22f, y) * (1f - smoothstep(156f, 188f, y))
            val envX = smoothstep(minX, minX + 20f, x) * (1f - smoothstep(minX + spanX - 20f, minX + spanX, x))
            val alpha = d.a * envY * envX
            if (alpha > 0.004f) {
                drawCircle(
                    color = Color(0xFFF0F9FF).copy(alpha = alpha.coerceIn(0f, 1f)),
                    radius = m.s(d.r),
                    center = Offset(m.x(x), m.y(y)),
                )
            }
        }
    }
}

private val BOLT_PTS = arrayOf(
    floatArrayOf(242f, 20f),
    floatArrayOf(220f, 74f),
    floatArrayOf(240f, 74f),
    floatArrayOf(210f, 154f),
)

private val BOLT_SEG_LENS = FloatArray(BOLT_PTS.size - 1) { i ->
    hypot(BOLT_PTS[i + 1][0] - BOLT_PTS[i][0], BOLT_PTS[i + 1][1] - BOLT_PTS[i][1])
}

private val BOLT_TOTAL_LEN = BOLT_SEG_LENS.sum()

private fun sampleBoltX(u: Float): Float {
    val target = clamp01(u) * BOLT_TOTAL_LEN
    var acc = 0f
    for (i in BOLT_SEG_LENS.indices) {
        val len = BOLT_SEG_LENS[i]
        if (target <= acc + len || i == BOLT_SEG_LENS.lastIndex) {
            val f = if (len > 0f) (target - acc) / len else 0f
            return BOLT_PTS[i][0] + (BOLT_PTS[i + 1][0] - BOLT_PTS[i][0]) * f
        }
        acc += len
    }
    return BOLT_PTS.last()[0]
}

private fun sampleBoltY(u: Float): Float {
    val target = clamp01(u) * BOLT_TOTAL_LEN
    var acc = 0f
    for (i in BOLT_SEG_LENS.indices) {
        val len = BOLT_SEG_LENS[i]
        if (target <= acc + len || i == BOLT_SEG_LENS.lastIndex) {
            val f = if (len > 0f) (target - acc) / len else 0f
            return BOLT_PTS[i][1] + (BOLT_PTS[i + 1][1] - BOLT_PTS[i][1]) * f
        }
        acc += len
    }
    return BOLT_PTS.last()[1]
}

private fun buildBoltSubpath(path: Path, m: ViewBoxMapper, uStart: Float, uEnd: Float): Boolean {
    val d0 = clamp01(uStart) * BOLT_TOTAL_LEN
    val d1 = clamp01(uEnd) * BOLT_TOTAL_LEN
    if (d1 <= d0) return false
    path.rewind()
    path.moveTo(m.x(sampleBoltX(uStart)), m.y(sampleBoltY(uStart)))
    var acc = 0f
    for (i in BOLT_SEG_LENS.indices) {
        val nextAcc = acc + BOLT_SEG_LENS[i]
        if (nextAcc > d0 && nextAcc < d1) {
            path.lineTo(m.x(BOLT_PTS[i + 1][0]), m.y(BOLT_PTS[i + 1][1]))
        }
        acc = nextAcc
    }
    path.lineTo(m.x(sampleBoltX(uEnd)), m.y(sampleBoltY(uEnd)))
    return true
}

// 3. Storm & Thunder: Refined Option B (Traveling Bolt Current + real-speed stepped strike)
private fun DrawScope.drawAnimStormNight(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    val baseCx = if (cache.isSquare) size.width * 0.5f else size.width * 0.72f
    val baseCy = if (cache.isSquare) size.height * 0.5f else size.height * 0.38f
    val r1 = cache.maxDim * 0.54f

    var leaderHead = 0f
    var flashIntensity = 0f
    var afterglow = 0f

    val period = 5.8f
    val tl = fract((t + 4.9f) / period) * period
    when {
        tl < 0.11f -> {
            leaderHead = (tl / 0.11f).pow(0.75f)
            flashIntensity = 0.85f * smoothstep(0f, 0.03f, tl)
            afterglow = 0.35f * leaderHead
        }
        tl < 0.25f -> {
            leaderHead = 1f
            val dt = tl - 0.11f
            flashIntensity = exp(-dt * 15f)
            afterglow = 0.65f * exp(-dt * 4.5f)
        }
        tl < 0.36f -> {
            leaderHead = 1f
            val u2 = (tl - 0.25f) / 0.11f
            flashIntensity = 0.68f * sin(u2 * PI).toFloat()
            afterglow = 0.48f + 0.22f * flashIntensity
        }
        tl < 1.30f -> {
            leaderHead = 1f
            val dt = tl - 0.36f
            afterglow = 0.48f * exp(-dt * 4.4f)
        }
    }

    val cloudBoost = flashIntensity * 0.20f + afterglow * 0.08f
    drawRect(
        brush = Brush.radialGradient(
            colorStops = arrayOf(
                0f to Color(0xFF8B5CF6).copy(alpha = (0.34f + cloudBoost).coerceIn(0f, 1f)),
                0.50f to Color(0xFF38BDF8).copy(alpha = (0.12f + cloudBoost * 0.55f).coerceIn(0f, 1f)),
                1f to Color.Transparent,
            ),
            center = Offset(baseCx, baseCy),
            radius = (r1 * (1f + cloudBoost * 0.35f)).coerceAtLeast(1f),
        ),
    )
    cache.stormDarkVignette?.let { drawRect(brush = it) }

    val fullBolt = cache.stormFullBoltPath ?: return
    drawPath(
        path = fullBolt,
        color = Color(0xFFA78BFA).copy(alpha = (0.11f + afterglow * 0.14f + flashIntensity * 0.16f).coerceIn(0f, 1f)),
        style = Stroke(width = scaledStroke(m.s(11f), 2.2f), cap = StrokeCap.Round, join = StrokeJoin.Round),
    )
    drawPath(
        path = fullBolt,
        color = Color(0xFFC4B5FD).copy(alpha = (0.20f + afterglow * 0.20f + flashIntensity * 0.24f).coerceIn(0f, 1f)),
        style = Stroke(width = scaledStroke(m.s(4.5f), 1.0f), cap = StrokeCap.Round, join = StrokeJoin.Round),
    )
    drawPath(
        path = fullBolt,
        brush = Brush.linearGradient(
            colorStops = arrayOf(
                0f to Color(0x1FE0E7FF),
                0.22f to Color(0xFFF5F3FF).copy(alpha = (0.76f + afterglow * 0.20f).coerceIn(0f, 1f)),
                0.72f to Color(0xFFA78BFA).copy(alpha = (0.48f + afterglow * 0.24f).coerceIn(0f, 1f)),
                1f to Color(0x0038BDF8),
            ),
            start = m.pt(242f, 20f),
            end = m.pt(210f, 154f),
        ),
        style = Stroke(width = scaledStroke(m.s(1.8f), 0.55f), cap = StrokeCap.Round, join = StrokeJoin.Round),
    )

    if (flashIntensity > 0.01f && leaderHead > 0.01f) {
        val activeBolt = scratch.pathA
        if (buildBoltSubpath(activeBolt, m, 0f, leaderHead)) {
            drawPath(
                path = activeBolt,
                color = Color(0xFFE0E7FF).copy(alpha = (0.34f * flashIntensity).coerceIn(0f, 1f)),
                style = Stroke(width = scaledStroke(m.s(6.5f), 1.4f), cap = StrokeCap.Round, join = StrokeJoin.Round),
            )
            drawPath(
                path = activeBolt,
                color = Color.White.copy(alpha = (0.95f * flashIntensity).coerceIn(0f, 1f)),
                style = Stroke(width = scaledStroke(m.s(2.2f), 0.65f), cap = StrokeCap.Round, join = StrokeJoin.Round),
            )
        }
        if (leaderHead < 0.99f) {
            val hPos = Offset(m.x(sampleBoltX(leaderHead)), m.y(sampleBoltY(leaderHead)))
            val sparkR = m.s(26f).coerceAtLeast(1f)
            drawCircle(
                brush = Brush.radialGradient(
                    colorStops = arrayOf(
                        0f to Color.White.copy(alpha = (0.75f * flashIntensity).coerceIn(0f, 1f)),
                        0.4f to Color(0xFFC4B5FD).copy(alpha = (0.32f * flashIntensity).coerceIn(0f, 1f)),
                        1f to Color.Transparent,
                    ),
                    center = hPos,
                    radius = sparkR,
                ),
                radius = sparkR,
                center = hPos,
            )
        }
    }
}

// 4. Sunny Vibes: Option C (Solar Corona Wheel)
private fun DrawScope.drawAnimSunnyDay(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val rayBrush = cache.sunnyRayBrush ?: return

    val sx = m.x(238f)
    val sy = m.y(66f)
    val sunCenter = Offset(sx, sy)
    val rayLen = m.s(165f).coerceAtLeast(1f)
    val count = 7
    val baseRot = 0.22f + t * (TWO_PI / 84f)
    val halfSpread = 0.125f
    val rayPath = scratch.pathA

    for (i in 0 until count) {
        val ang = baseRot + (i.toFloat() / count) * TWO_PI
        val fanDir = cos(ang - 2.45f)
        val sectorWeight = 0.26f + 0.74f * clamp01((fanDir + 0.55f) / 1.55f)
        rayPath.rewind()
        rayPath.moveTo(sx, sy)
        rayPath.lineTo(sx + cos(ang - halfSpread) * rayLen, sy + sin(ang - halfSpread) * rayLen)
        rayPath.lineTo(sx + cos(ang + halfSpread) * rayLen, sy + sin(ang + halfSpread) * rayLen)
        rayPath.close()
        drawPath(path = rayPath, brush = rayBrush, alpha = sectorWeight.coerceIn(0f, 1f))
    }
    drawCircle(color = Color(0xFFFEF08A).copy(alpha = 0.20f), radius = m.s(18f), center = sunCenter)
    drawCircle(color = Color(0xFFFDE68A).copy(alpha = 0.34f), radius = m.s(10f), center = sunCenter)
}

// =========================================================================
// MOMENTS & WEEKDAYS (8)
// =========================================================================

// 5. Drive Mix: Option C (Horizon Cruise & Aurora)
private val DRIVE_RAYS_BX = floatArrayOf(195f, 265f, 345f, 420f)

private fun DrawScope.drawAnimDrive(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    val lw = scaledStroke(if (cache.isSquare) m.s(1f) else size.width / 400f, 0.55f)
    cache.ambientGlow?.let { drawRect(brush = it) }

    val hx = 225f + 150f * (0.5f + 0.5f * sin(t * 0.52f))
    val horizonY = m.y(125f)
    cache.driveAuroraBrush?.let { aurora ->
        val auroraR = m.sw(95f).coerceAtLeast(1f)
        translate(left = m.x(hx), top = horizonY) {
            drawCircle(brush = aurora, radius = auroraR, center = Offset.Zero)
        }
    }

    val gridColor = Color(0x2E33FFB0)
    drawLine(gridColor, Offset(m.x(180f), horizonY), Offset(m.x(410f), horizonY), strokeWidth = lw)
    val vp = Offset(m.x(295f), horizonY)
    for (bx in DRIVE_RAYS_BX) {
        drawLine(gridColor, vp, Offset(m.x(bx), m.y(220f)), strokeWidth = lw)
    }

    for (i in 0 until 6) {
        val u = fract(i / 6f + t * 0.16f)
        val depth = u.pow(2.2f)
        val y = 125f + 95f * depth
        val leftX = 295f + (195f - 295f) * depth
        val rightX = 295f + (420f - 295f) * depth
        val alpha = 0.22f * smoothstep(0f, 0.25f, u) * (1f - smoothstep(0.88f, 1.0f, u))
        if (alpha > 0.005f) {
            val py = m.y(y)
            drawLine(
                color = Color(0xFF33FFB0).copy(alpha = alpha.coerceIn(0f, 1f)),
                start = Offset(m.x(leftX), py),
                end = Offset(m.x(rightX), py),
                strokeWidth = lw,
            )
        }
    }

    val pulse = 0.16f + 0.08f * sin(t * 0.9f)
    drawLine(
        brush = Brush.horizontalGradient(
            colorStops = arrayOf(
                0f to Color.Transparent,
                0.45f to Color(0xFF33FFB0).copy(alpha = pulse.coerceIn(0f, 1f)),
                0.75f to Color(0xFFF472F4).copy(alpha = (pulse * 0.85f).coerceIn(0f, 1f)),
                1f to Color.Transparent,
            ),
            startX = m.x(180f),
            endX = m.x(410f),
        ),
        start = Offset(m.x(180f), horizonY),
        end = Offset(m.x(410f), horizonY),
        strokeWidth = lw * 1.4f,
    )
}

// 6. Late Night: Option C (Nocturnal Silk Ribbons)
private fun lateNightWaveY(x: Float, t: Float, speed: Float, ampScale: Float, phaseOffset: Float): Float {
    val u = (x - 24f) / (232f - 24f)
    val env = sin(clamp01(u) * PI).toFloat()
    val w1 = sin(u * PI.toFloat() * 2.35f - t * speed + phaseOffset) * 23f
    val w2 = sin(u * PI.toFloat() * 4.1f - t * speed * 1.42f + phaseOffset * 1.6f) * 8.5f
    return 104f + (w1 + w2) * (0.35f + 0.65f * env) * ampScale
}

private class LateNightRibbonSpec(
    val spd: Float,
    val amp: Float,
    val ph: Float,
    val dy: Float,
    val w: Float,
    val a: Float,
    val halo: Boolean,
)

private val LN_RIBBONS = arrayOf(
    LateNightRibbonSpec(0.58f, 1.0f, 0.0f, 0f, 1.5f, 0.92f, true),
    LateNightRibbonSpec(0.44f, 0.72f, 1.15f, 9f, 1.0f, 0.44f, false),
    LateNightRibbonSpec(0.34f, 0.54f, 2.35f, -8f, 0.85f, 0.28f, false),
)

private val LN_STARS = arrayOf(
    floatArrayOf(116f, 56f, 1.4f, 0.48f, 0.73f, 0.4f),
    floatArrayOf(176f, 46f, 1.8f, 0.54f, 0.57f, 2.1f),
    floatArrayOf(204f, 138f, 1.3f, 0.38f, 0.89f, 4.3f),
)

private val LN_STAR_COLORS = arrayOf(
    Color(0xFFE9D5FF),
    Color(0xFFBAE6FD),
    Color(0xFFD8B4FE),
)

private val LN_MOTES = arrayOf(
    floatArrayOf(96f, 0.1f, 6.5f, 1.1f),
    floatArrayOf(148f, 0.4f, 5.5f, 1.3f),
    floatArrayOf(192f, 0.7f, 7.0f, 1.0f),
    floatArrayOf(214f, 0.9f, 5.8f, 1.2f),
)

private fun DrawScope.drawAnimLateNight(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    drawLine(
        color = Color(0x1FD8B4FE),
        start = m.pt(48f, 106f),
        end = m.pt(226f, 106f),
        strokeWidth = scaledStroke(m.s(0.9f), 0.45f),
    )

    val path = scratch.pathA
    val brushes = cache.lateNightRibbonBrushes
    for (idx in LN_RIBBONS.indices) {
        val rb = LN_RIBBONS[idx]
        if (rb.halo) {
            path.rewind()
            for (i in 0..60) {
                val x = 24f + (232f - 24f) * (i / 60f)
                val y = lateNightWaveY(x, t, rb.spd, rb.amp, rb.ph) + rb.dy
                if (i == 0) path.moveTo(m.x(x), m.y(y)) else path.lineTo(m.x(x), m.y(y))
            }
            drawPath(
                path = path,
                color = Color(0x1CC084FC),
                style = Stroke(width = scaledStroke(m.s(9f), 1.8f), cap = StrokeCap.Round),
            )
        }
        path.rewind()
        for (i in 0..60) {
            val x = 28f + (232f - 28f) * (i / 60f)
            val y = lateNightWaveY(x, t, rb.spd, rb.amp, rb.ph) + rb.dy
            if (i == 0) path.moveTo(m.x(x), m.y(y)) else path.lineTo(m.x(x), m.y(y))
        }
        brushes.getOrNull(idx)?.let { brush ->
            drawPath(
                path = path,
                brush = brush,
                style = Stroke(width = scaledStroke(m.s(rb.w), 0.45f), cap = StrokeCap.Round),
            )
        }
    }

    for (i in LN_STARS.indices) {
        val s = LN_STARS[i]
        val tw = 0.75f + 0.25f * sin(t * s[4] + s[5])
        drawCircle(
            color = LN_STAR_COLORS[i].copy(alpha = (s[3] * tw).coerceIn(0f, 1f)),
            radius = m.s(s[2]),
            center = m.pt(s[0], s[1]),
        )
    }

    for (d in LN_MOTES) {
        val u = fract(d[1] + t * d[2] / 150f)
        val y = 165f - u * 130f
        val x = d[0] + sin(t * 0.45f + d[1] * 8f) * 5f
        val a = 0.34f * sin(u * PI).toFloat()
        if (a > 0.004f) {
            drawCircle(
                color = Color(0xFFD8B4FE).copy(alpha = a.coerceIn(0f, 1f)),
                radius = m.s(d[3]),
                center = m.pt(x, y),
            )
        }
    }
}

// 9. Morning Lift: Option B (Dawn Halo Arc)
private val ANIM_MORNING_BARS = arrayOf(
    floatArrayOf(42f, 114f, 178f, 1.2f, 1.0f, 0.0f),
    floatArrayOf(86f, 128f, 130f, 1.1f, 0.78f, 1.1f),
    floatArrayOf(112f, 142f, 92f, 1.0f, 0.52f, 2.3f),
    floatArrayOf(134f, 156f, 54f, 0.9f, 0.32f, 3.4f),
)

private fun DrawScope.drawAnimMorning(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }

    val alphaBoost = 0.03f * sin(t * 0.7f)
    val sunR = m.s(42f)
    val cx = m.x(152f)
    val cy = m.y(114f)
    drawArc(
        brush = Brush.verticalGradient(
            colorStops = arrayOf(
                0f to Color(0xFFFDE68A).copy(alpha = (0.38f + alphaBoost).coerceIn(0f, 1f)),
                1f to Color(0xFFFDA4AF).copy(alpha = (0.08f + alphaBoost * 0.35f).coerceIn(0f, 1f)),
            ),
            startY = m.y(72f),
            endY = cy,
        ),
        startAngle = 180f,
        sweepAngle = 180f,
        useCenter = true,
        topLeft = Offset(cx - sunR, cy - sunR),
        size = Size(sunR * 2f, sunR * 2f),
    )

    val ringR = m.s(56f)
    drawArc(
        color = Color(0xFFFDA4AF).copy(alpha = (0.24f + alphaBoost * 0.4f).coerceIn(0f, 1f)),
        startAngle = 180f,
        sweepAngle = 180f,
        useCenter = false,
        topLeft = Offset(cx - ringR, cy - ringR),
        size = Size(ringR * 2f, ringR * 2f),
        style = Stroke(width = scaledStroke(m.s(1f), 0.45f)),
    )

    for (i in 0 until 2) {
        val u = fract(t / 5.4f + i * 0.5f)
        val r = m.s(42f + 44f * u.pow(0.75f))
        val a = 0.28f * smoothstep(0f, 0.14f, u) * (1f - u).pow(1.8f)
        if (a > 0.004f) {
            drawArc(
                color = Color(0xFFFED7AA).copy(alpha = a.coerceIn(0f, 1f)),
                startAngle = 180f,
                sweepAngle = 180f,
                useCenter = false,
                topLeft = Offset(cx - r, cy - r),
                size = Size(r * 2f, r * 2f),
                style = Stroke(width = scaledStroke(m.s(1.0f), 0.45f)),
            )
        }
    }

    val shimmerT = t * 0.45f
    val cr = CornerRadius(m.s(0.6f), m.s(0.6f))
    for (b in ANIM_MORNING_BARS) {
        val x0 = m.x(b[0])
        val x1 = m.x(b[0] + b[2])
        val a = b[4]
        val c = 0.25f + 0.50f * (0.5f + 0.5f * sin(shimmerT * 0.9f - b[5]))
        val p0 = (c - 0.24f).coerceIn(0.001f, 0.997f)
        val p1 = c.coerceIn(p0 + 0.001f, 0.998f)
        val p2 = (c + 0.24f).coerceIn(p1 + 0.001f, 0.999f)
        drawRoundRect(
            brush = Brush.horizontalGradient(
                colorStops = arrayOf(
                    0f to Color.Transparent,
                    p0 to Color(0xFFFED7AA).copy(alpha = (0.28f * a).coerceIn(0f, 1f)),
                    p1 to Color(0xFFFEF08A).copy(alpha = (0.68f * a).coerceIn(0f, 1f)),
                    p2 to Color(0xFFFED7AA).copy(alpha = (0.24f * a).coerceIn(0f, 1f)),
                    1f to Color(0xFFFDA4AF).copy(alpha = (0.06f * a).coerceIn(0f, 1f)),
                ),
                startX = x0,
                endX = x1,
            ),
            topLeft = Offset(x0, m.y(b[1])),
            size = Size(x1 - x0, scaledStroke(m.s(b[3]), 0.55f)),
            cornerRadius = cr,
        )
    }
}

// 10. Deep Focus: Option C (Astrolabe Vernier Rings)
private val ANIM_FOCUS_DOTS = arrayOf(
    102f to 52f, 126f to 52f, 174f to 52f, 198f to 52f,
    102f to 76f, 198f to 76f, 102f to 124f, 198f to 124f,
    102f to 148f, 126f to 148f, 174f to 148f, 198f to 148f,
)

private val ANIM_FOCUS_TICKS = arrayOf(
    floatArrayOf(150f, 38f, 150f, 46f),
    floatArrayOf(204f, 100f, 212f, 100f),
    floatArrayOf(150f, 154f, 150f, 162f),
    floatArrayOf(88f, 100f, 96f, 100f),
)

private fun DrawScope.drawAnimFocus(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val cx = m.x(150f)
    val cy = m.y(100f)
    val center = Offset(cx, cy)

    val dotR = m.s(1.1f)
    for ((dx, dy) in ANIM_FOCUS_DOTS) {
        val a = 0.14f + 0.22f * (0.5f + 0.5f * sin((dx + dy) * 0.04f - t * 0.9f))
        drawCircle(
            color = Color(0xFF5EEAD4).copy(alpha = a.coerceIn(0f, 1f)),
            radius = dotR,
            center = m.pt(dx, dy),
        )
    }

    val outerR = m.s(48f)
    val innerR = m.s(26f)
    drawCircle(color = Color(0x385EEAD4), radius = outerR, center = center, style = Stroke(width = scaledStroke(m.s(1f), 0.45f)))
    drawCircle(color = Color(0x5C5EEAD4), radius = innerR, center = center, style = Stroke(width = scaledStroke(m.s(1.1f), 0.45f)))

    val tickW = scaledStroke(m.s(1f), 0.45f)
    for (tk in ANIM_FOCUS_TICKS) {
        drawLine(Color(0x575EEAD4), m.pt(tk[0], tk[1]), m.pt(tk[2], tk[3]), strokeWidth = tickW, cap = StrokeCap.Round)
    }
    drawCircle(color = Color(0xBD5EEAD4), radius = m.s(4.2f), center = center)

    val aOutDeg = -55f + radToDeg(t * (TWO_PI / 24f))
    val aInDeg = 35f + radToDeg(-t * (TWO_PI / 34f))
    val outerSweep = radToDeg(0.65f)
    val innerSweep = radToDeg(0.85f)
    val outerStroke = Stroke(width = scaledStroke(m.s(1.35f), 0.50f), cap = StrokeCap.Round)
    val innerStroke = Stroke(width = scaledStroke(m.s(1.4f), 0.50f), cap = StrokeCap.Round)
    val outerTopLeft = Offset(cx - outerR, cy - outerR)
    val outerSize = Size(outerR * 2f, outerR * 2f)
    val innerTopLeft = Offset(cx - innerR, cy - innerR)
    val innerSize = Size(innerR * 2f, innerR * 2f)

    for (k in 0 until 2) {
        drawArc(
            color = Color(0x8F5EEAD4),
            startAngle = aOutDeg + k * 180f,
            sweepAngle = outerSweep,
            useCenter = false,
            topLeft = outerTopLeft,
            size = outerSize,
            style = outerStroke,
        )
        drawArc(
            color = Color(0x9E99F6E4),
            startAngle = aInDeg + k * 180f,
            sweepAngle = innerSweep,
            useCenter = false,
            topLeft = innerTopLeft,
            size = innerSize,
            style = innerStroke,
        )
    }
}

// 11. Evening Unwind: Option C (Dusk Veil & Starlight)
private val EU_BANDS = arrayOf(
    floatArrayOf(210f, 150f, 170f, 1.0f, 0.0f),
    floatArrayOf(242f, 164f, 138f, 0.72f, 1.5f),
    floatArrayOf(276f, 178f, 104f, 0.48f, 2.9f),
)

private val EU_STARS = arrayOf(
    floatArrayOf(268f, 54f, 1.4f, 0.45f, 0.71f, 0.2f),
    floatArrayOf(352f, 118f, 1.2f, 0.35f, 0.53f, 1.9f),
    floatArrayOf(284f, 126f, 1.1f, 0.30f, 0.89f, 3.7f),
)

private fun DrawScope.drawAnimEveningUnwind(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    val drift = sin(t * 0.35f) * size.width * 0.04f
    val glowCx = (if (cache.isSquare) size.width * 0.5f else size.width * 0.78f) + drift
    val glowCy = if (cache.isSquare) size.height * 0.5f else size.height * 0.46f
    cache.eveningGlowUnitBrush?.let { glow ->
        translate(left = glowCx, top = glowCy) {
            drawCircle(brush = glow, radius = (cache.maxDim * 0.58f).coerceAtLeast(1f), center = Offset.Zero)
        }
    }

    cache.eveningCrescentPath?.let { crescent ->
        drawPath(
            path = crescent,
            color = Color(0xFFFED7AA).copy(alpha = (0.28f + 0.05f * sin(t * 0.42f)).coerceIn(0f, 1f)),
        )
    }

    for (s in EU_STARS) {
        val tw = 0.55f + 0.45f * sin(t * s[4] * 1.1f + s[5])
        drawCircle(
            color = Color(0xFFFDE68A).copy(alpha = (s[3] * tw).coerceIn(0f, 1f)),
            radius = m.s(s[2]),
            center = m.pt(s[0], s[1]),
        )
    }

    val bloom = 0.5f + 0.5f * sin(t * 0.82f)
    cache.eveningStarHaloBrush?.let { halo ->
        drawCircle(
            brush = halo,
            radius = m.s(15f).coerceAtLeast(1f),
            center = m.pt(250f, 90.8f),
            alpha = bloom.coerceIn(0f, 1f),
        )
    }
    drawStar4Into(
        path = scratch.pathA,
        m = m,
        cx = 250f,
        cy = 90.8f,
        rOut = 4.8f + 1.0f * bloom,
        rIn = 1.4f,
        color = Color(0xFFFDE68A).copy(alpha = (0.34f + 0.24f * bloom).coerceIn(0f, 1f)),
    )

    val cr = CornerRadius(m.s(1f), m.s(1f))
    val bh = scaledStroke(m.s(1.2f), 0.55f)
    for (b in EU_BANDS) {
        val x0 = m.x(b[0])
        val x1 = m.x(b[0] + b[2])
        val a = b[3]
        val c = 0.2f + 0.6f * (0.5f + 0.5f * sin(t * 0.75f - b[4]))
        val p0 = (c - 0.25f).coerceIn(0.001f, 0.997f)
        val p1 = c.coerceIn(p0 + 0.001f, 0.998f)
        val p2 = (c + 0.25f).coerceIn(p1 + 0.001f, 0.999f)
        drawRoundRect(
            brush = Brush.horizontalGradient(
                colorStops = arrayOf(
                    0f to Color.Transparent,
                    p0 to Color(0xFFFDBA74).copy(alpha = (0.14f * a).coerceIn(0f, 1f)),
                    p1 to Color(0xFFFEEBBE).copy(alpha = (0.42f * a).coerceIn(0f, 1f)),
                    p2 to Color(0xFFF472B6).copy(alpha = (0.12f * a).coerceIn(0f, 1f)),
                    1f to Color(0xFFF472B6).copy(alpha = (0.04f * a).coerceIn(0f, 1f)),
                ),
                startX = x0,
                endX = x1,
            ),
            topLeft = Offset(x0, m.y(b[1])),
            size = Size(x1 - x0, bh),
            cornerRadius = cr,
        )
    }
}

// 12. Dinner Groove: Option B (Table Glass Reflections)
private class DinnerCandleSpec(
    val x: Float,
    val y: Float,
    val w: Float,
    val h: Float,
    val r: Float,
    val warm: Boolean,
    val a: Float,
    val ph: Float,
    val dotX: Float = Float.NaN,
    val dotY: Float = Float.NaN,
    val dotR: Float = 0f,
    val dotA: Float = 0f,
)

private val DG_CANDLES = arrayOf(
    DinnerCandleSpec(108f, 88f, 10f, 66f, 5f, false, 1.0f, 0.2f),
    DinnerCandleSpec(128f, 62f, 12f, 92f, 6f, true, 1.0f, 1.5f, 134f, 78f, 2.0f, 0.62f),
    DinnerCandleSpec(150f, 48f, 14f, 106f, 7f, true, 1.0f, 2.7f, 157f, 64f, 2.4f, 0.76f),
    DinnerCandleSpec(174f, 72f, 11f, 82f, 5.5f, false, 1.0f, 4.1f, 179.5f, 86f, 1.6f, 0.55f),
    DinnerCandleSpec(194f, 98f, 9f, 56f, 4.5f, false, 0.75f, 5.3f),
)

private fun DrawScope.drawAnimDinnerGroove(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }

    for (idx in DG_CANDLES.indices) {
        val c = DG_CANDLES[idx]
        val topLeft = m.pt(c.x, c.y)
        val sz = Size(m.s(c.w), m.s(c.h))
        val cr = m.s(c.r)
        val pillarBrush = cache.dinnerPillarBrushes.getOrNull(idx) ?: continue
        drawRoundRect(
            brush = pillarBrush,
            topLeft = topLeft,
            size = sz,
            cornerRadius = CornerRadius(cr, cr),
        )

        val up = fract(t * 0.16f + c.ph / 6f)
        val sy = c.y + c.h * (1f - up)
        val env = sin(up * PI).toFloat()
        if (env > 0.01f) {
            val clipPillar = cache.dinnerPillarClips.getOrNull(idx)
            val sheenBrush = cache.dinnerSheenUnitBrushes.getOrNull(idx)
            if (clipPillar != null && sheenBrush != null) {
                val sheenR = m.s(c.w * 1.4f).coerceAtLeast(1f)
                clipPath(clipPillar) {
                    translate(left = m.x(c.x + c.w * 0.5f), top = m.y(sy)) {
                        drawCircle(
                            brush = sheenBrush,
                            radius = sheenR,
                            center = Offset.Zero,
                            alpha = env.coerceIn(0f, 1f),
                        )
                    }
                }
            }
        }

        if (!c.dotX.isNaN()) {
            val br = 0.86f + 0.22f * sin(t * 1.15f + c.ph)
            val dCenter = m.pt(c.dotX, c.dotY)
            cache.dinnerFlameHaloBrushes.getOrNull(idx)?.let { halo ->
                drawCircle(
                    brush = halo,
                    radius = m.s(c.dotR * 4.5f).coerceAtLeast(1f),
                    center = dCenter,
                    alpha = br.coerceIn(0f, 1f),
                )
            }
            drawCircle(
                color = Color(0xFFFEF3C7).copy(alpha = (c.dotA * br).coerceIn(0f, 1f)),
                radius = m.s(c.dotR),
                center = dCenter,
            )
        }
    }

    // Mirrored liquid candle reflections below table hairline y = 156
    val refTopY = m.y(157f)
    val refCr = CornerRadius(m.s(3f), m.s(3f))
    val refH = m.s(22f)
    cache.dinnerRefBrush?.let { refBrush ->
        for (c in DG_CANDLES) {
            val waveShift = sin(t * 1.2f + c.ph) * 2.5f
            drawRoundRect(
                brush = refBrush,
                topLeft = Offset(m.x(c.x + waveShift * 0.4f), refTopY),
                size = Size(m.s(c.w), refH),
                cornerRadius = refCr,
                alpha = c.a,
            )
        }
    }

    val ripW = scaledStroke(m.s(0.9f), 0.45f)
    val ripLen = m.s(92f)
    cache.dinnerRippleUnitBrush?.let { ripBrush ->
        for (i in 0 until 3) {
            val ry = m.y(161f + i * 7f)
            val shift = sin(t * (1.1f - i * 0.18f) + i * 1.8f) * 14f
            translate(left = m.x(106f + shift), top = ry) {
                drawLine(
                    brush = ripBrush,
                    start = Offset.Zero,
                    end = Offset(ripLen, 0f),
                    strokeWidth = ripW,
                    alpha = (0.24f - i * 0.06f).coerceIn(0f, 1f),
                )
            }
        }
    }

    drawLine(
        color = Color(0x3DFBBF24),
        start = m.pt(86f, 156f),
        end = m.pt(218f, 156f),
        strokeWidth = scaledStroke(m.s(1f), 0.45f),
        cap = StrokeCap.Round,
    )
}

// 13. Weekend Warmup (friday_night): Option A (Staggered Starlight Glint)
private class FnStarSpec(
    val cx: Float,
    val cy: Float,
    val rOut: Float,
    val rIn: Float,
    val color: Color,
    val a: Float,
    val f: Float,
    val p: Float,
)

private val FN_STARS = arrayOf(
    FnStarSpec(318f, 87f, 11.0f, 2.8f, Color(0xFFF5D0FE), 0.62f, 0.82f, 0.3f),
    FnStarSpec(276f, 119f, 7.0f, 1.8f, Color(0xFF33FFB0), 0.46f, 0.67f, 2.1f),
    FnStarSpec(352f, 130f, 6.0f, 1.6f, Color(0xFFF472F4), 0.52f, 0.95f, 3.9f),
    FnStarSpec(286f, 62.1f, 4.1f, 1.1f, Color(0xFF7DD3FC), 0.44f, 0.74f, 5.2f),
)

private class FnDotSpec(val cx: Float, val cy: Float, val r: Float, val color: Color, val a: Float, val p: Float)

private val FN_DOTS = arrayOf(
    FnDotSpec(338f, 60f, 1.4f, Color.White, 0.45f, 0.5f),
    FnDotSpec(308f, 142f, 1.3f, Color(0xFFF5D0FE), 0.38f, 2.4f),
    FnDotSpec(252f, 86f, 1.2f, Color(0xFFF472F4), 0.34f, 4.1f),
)

private fun DrawScope.drawAnimFridayNight(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }

    for (idx in FN_STARS.indices) {
        val s = FN_STARS[idx]
        val glint = (0.5f + 0.5f * sin(t * s.f + s.p)).pow(2.2f)
        cache.fnStarHaloBrushes.getOrNull(idx)?.let { halo ->
            drawCircle(
                brush = halo,
                radius = m.s(s.rOut * 2.1f).coerceAtLeast(1f),
                center = m.pt(s.cx, s.cy),
                alpha = glint.coerceIn(0f, 1f),
            )
        }
        drawStar4Into(
            path = scratch.pathA,
            m = m,
            cx = s.cx,
            cy = s.cy,
            rOut = s.rOut * (0.85f + 0.28f * glint),
            rIn = s.rIn * (0.9f + 0.12f * glint),
            color = s.color.copy(alpha = (s.a * (0.68f + 0.45f * glint)).coerceIn(0f, 1f)),
        )
    }

    for (d in FN_DOTS) {
        val tw = 0.65f + 0.35f * sin(t * 0.9f + d.p)
        drawCircle(
            color = d.color.copy(alpha = (d.a * tw).coerceIn(0f, 1f)),
            radius = m.s(d.r),
            center = m.pt(d.cx, d.cy),
        )
    }
}

// 14. Sunday Morning Coffee: Option A (Sunlit Motes & Slat Glow)
private class SlatSpec(val xTop: Float, val w: Float, val a: Float, val ph: Float)

private val SM_SLATS = arrayOf(
    SlatSpec(152f, 26f, 0.42f, 0.0f),
    SlatSpec(186f, 22f, 0.68f, 0.9f),
    SlatSpec(216f, 16f, 0.52f, 1.8f),
    SlatSpec(252f, 18f, 0.34f, 2.7f),
)

private val SM_MOTES = arrayOf(
    floatArrayOf(165f, 0.08f, 1.8f, 0.042f),
    floatArrayOf(196f, 0.31f, 1.4f, 0.036f),
    floatArrayOf(224f, 0.56f, 2.1f, 0.046f),
    floatArrayOf(192f, 0.78f, 1.3f, 0.038f),
    floatArrayOf(168f, 0.45f, 1.5f, 0.032f),
    floatArrayOf(260f, 0.90f, 1.4f, 0.040f),
)

private fun pointInSundaySlat(x: Float, y: Float): Boolean {
    val topX = x + 0.48f * y
    for (s in SM_SLATS) {
        if (topX >= s.xTop && topX <= s.xTop + s.w) return true
    }
    return false
}

private fun DrawScope.drawAnimSundayMorning(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }

    for (idx in SM_SLATS.indices) {
        val s = SM_SLATS[idx]
        val cloud = (0.78f + 0.32f * (0.5f + 0.5f * sin(s.ph - t * 0.48f))).coerceIn(0f, 1f)
        val path = cache.sundaySlatPaths.getOrNull(idx) ?: continue
        val brush = cache.sundaySlatBrushes.getOrNull(idx) ?: continue
        drawPath(path = path, brush = brush, alpha = cloud)
    }

    val moteBrush = cache.sundayMoteUnitBrush ?: return
    val baseR = m.s(SUNDAY_MOTE_BASE_R).coerceAtLeast(1f)
    for (mt in SM_MOTES) {
        val u = fract(mt[1] + t * mt[3])
        val y = 14f + u * 172f
        val x = mt[0] - 0.48f * y + sin(t * 0.45f + mt[1] * 12f) * 7f
        val lit = if (pointInSundaySlat(x, y)) 1.0f else 0.18f
        val env = sin(u * PI).toFloat().coerceAtLeast(0f).pow(0.7f)
        val a = (0.62f * lit * env).coerceIn(0f, 1f)
        if (a > 0.01f) {
            val sc = mt[2]
            translate(left = m.x(x), top = m.y(y)) {
                scale(scaleX = sc, scaleY = sc, pivot = Offset.Zero) {
                    drawCircle(brush = moteBrush, radius = baseR, center = Offset.Zero, alpha = a)
                }
            }
        }
    }
}

// =========================================================================
// COLLECTION & DECADES (5)
// =========================================================================

// 7. Forgotten Gems: Option A (Velvet Turntable Sheen)
private val FG_GROOVES = arrayOf(
    floatArrayOf(24f, 0.26f, 1.2f),
    floatArrayOf(40f, 0.20f, 1.0f),
    floatArrayOf(56f, 0.16f, 1.0f),
    floatArrayOf(72f, 0.12f, 0.9f),
    floatArrayOf(88f, 0.08f, 0.9f),
)

private fun DrawScope.drawAnimForgottenGems(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val cx = m.x(222f)
    val cy = m.y(86f)
    val center = Offset(cx, cy)
    val outerR = m.s(94f).coerceAtLeast(2f)
    val axis = -0.58f + t * (TWO_PI / 14f)

    val annulus = cache.fgAnnulusPath
    val sheenBrush = cache.fgSheenBrush
    if (annulus != null && sheenBrush != null) {
        val outerTopLeft = Offset(cx - outerR, cy - outerR)
        val outerSize = Size(outerR * 2f, outerR * 2f)
        clipPath(annulus) {
            for (k in 0 until 2) {
                val a0 = axis + k * PI.toFloat()
                for (i in 0 until 12) {
                    val f = (i + 0.5f) / 12f
                    val bell = sin(f * PI).toFloat().coerceAtLeast(0f).pow(2.2f)
                    val sA = a0 - 0.42f + 0.84f * (i / 12f)
                    val eA = a0 - 0.42f + 0.84f * ((i + 1) / 12f) + 0.005f
                    drawArc(
                        brush = sheenBrush,
                        startAngle = radToDeg(sA),
                        sweepAngle = radToDeg(eA - sA),
                        useCenter = true,
                        topLeft = outerTopLeft,
                        size = outerSize,
                        alpha = bell.coerceIn(0f, 1f),
                    )
                }
            }
        }
    }

    for (g in FG_GROOVES) {
        drawCircle(
            color = Color(0xFFFFD166).copy(alpha = g[1]),
            radius = m.s(g[0]),
            center = center,
            style = Stroke(width = scaledStroke(m.s(g[2]), 0.45f)),
        )
    }

    val specSweep = radToDeg(0.48f)
    for (g in FG_GROOVES) {
        val r = m.s(g[0])
        val tl = Offset(cx - r, cy - r)
        val sz = Size(r * 2f, r * 2f)
        val st = Stroke(width = scaledStroke(m.s(g[2] + 0.15f), 0.48f), cap = StrokeCap.Round)
        val col = Color(0xFFFFE8A3).copy(alpha = (g[1] * 0.95f).coerceIn(0f, 1f))
        for (k in 0 until 2) {
            val a = axis + k * PI.toFloat()
            drawArc(
                color = col,
                startAngle = radToDeg(a - 0.24f),
                sweepAngle = specSweep,
                useCenter = false,
                topLeft = tl,
                size = sz,
                style = st,
            )
        }
    }

    drawCircle(color = Color(0x38FFD166), radius = m.s(10f), center = center)
    drawCircle(color = Color(0x59FFD166), radius = m.s(10f), center = center, style = Stroke(width = scaledStroke(m.s(1f), 0.45f)))
    drawCircle(color = Color(0xFF1C1028), radius = m.s(2.8f), center = center)
}

// 15. Fresh Arrivals: Option A (Traveling Audio Wave)
private val FA_BARS_DATA = arrayOf(
    132f to 22f, 142f to 46f, 152f to 14f, 162f to 66f, 172f to 38f,
    182f to 74f, 192f to 42f, 202f to 58f, 212f to 30f, 222f to 18f,
)

private fun DrawScope.drawAnimFreshArrivals(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val cy = 89f
    val bw = m.s(4f)
    val cr = CornerRadius(m.s(2f), m.s(2f))
    for (i in FA_BARS_DATA.indices) {
        val (bx, baseH) = FA_BARS_DATA[i]
        val w1 = sin((i - 3.5f) * 0.58f - t * 1.45f + 0.95f)
        val w2 = sin(i * 1.15f - t * 0.92f + 1.1f)
        val mod = 0.90f + 0.18f * (0.65f * w1 + 0.35f * w2)
        val bh = maxOf(10f, baseH * mod)
        val alpha = 0.25f + 0.15f * clamp01(0.5f + 0.5f * w1)
        drawRoundRect(
            color = Color(0xFF33FFB0).copy(alpha = alpha.coerceIn(0f, 1f)),
            topLeft = Offset(m.x(bx), m.y(cy - bh * 0.5f)),
            size = Size(bw, m.s(bh)),
            cornerRadius = cr,
        )
    }
}

// 8. 80s Wave: Option B
private val D80_YS = floatArrayOf(196f, 216f, 238f)

private fun DrawScope.drawAnimDecade80s(cache: MixSleeveSizeCache) {
    val m = cache.mapper
    cache.decade80sWash?.let { drawRect(brush = it) }
    val lw = scaledStroke(m.s(1f), 0.50f)
    for (y in D80_YS) {
        val py = m.y(y)
        drawLine(Color(0x3822D3EE), Offset(m.x(0f), py), Offset(m.x(260f), py), strokeWidth = lw)
    }
}

// 16. 90s Mix: Option B
private fun DrawScope.drawAnimDecade90s(cache: MixSleeveSizeCache) {
    val m = cache.mapper
    val x0 = if (cache.isSquare) 30f else 96f
    val y0 = if (cache.isSquare) 30f else 0f
    val x1 = if (cache.isSquare) 230f else 260f
    val y1 = if (cache.isSquare) 230f else 220f
    val r = m.s(1.15f)
    val col = Color(0x29FDA4AF)
    val startY = floor((y0 - 4f) / 11f) * 11f + 4f
    val startX = floor((x0 - 4f) / 11f) * 11f + 4f
    clipRect(left = m.x(x0), top = m.y(y0), right = m.x(x1), bottom = m.y(y1)) {
        var y = startY
        while (y <= y1 + 2f) {
            var x = startX
            while (x <= x1 + 2f) {
                drawCircle(color = col, radius = r, center = m.pt(x, y))
                x += 11f
            }
            y += 11f
        }
    }
}

// 17. 2000s Mix: Option B
private fun DrawScope.drawAnimDecade2000s(cache: MixSleeveSizeCache) {
    val tri = cache.decade2000sTriPath ?: return
    val brush = cache.decade2000sTriBrush ?: return
    drawPath(path = tri, brush = brush)
}

// =========================================================================
// ROLLING (3) & FALLBACK (1)
// =========================================================================

private class ComfortWaveSpec(
    val x0: Float,
    val x1: Float,
    val y0: Float,
    val amp: Float,
    val a: Float,
    val sw: Float,
    val spd: Float,
    val ph: Float,
)

private val COMFORT_WAVES = arrayOf(
    ComfortWaveSpec(96f, 296f, 86f, 13f, 0.34f, 1.3f, 0.78f, 0.0f),
    ComfortWaveSpec(84f, 308f, 102f, 13f, 0.24f, 1.1f, 0.62f, 0.9f),
    ComfortWaveSpec(108f, 308f, 118f, 12f, 0.15f, 1.0f, 0.48f, 1.8f),
)

// 18. Comfort Zone (conservative): Option A (Smooth Phase Drift)
private fun DrawScope.drawAnimRollingComfort(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val center = m.pt(194f, 94f)
    drawCircle(color = Color(0x2E33FFB0), radius = m.s(26f), center = center, style = Stroke(width = scaledStroke(m.s(1f), 0.45f)))

    val path = scratch.pathA
    for (wv in COMFORT_WAVES) {
        path.rewind()
        for (i in 0..52) {
            val u = i / 52f
            val x = wv.x0 + (wv.x1 - wv.x0) * u
            val y = wv.y0 - sin(u * TWO_PI - t * wv.spd + wv.ph) * wv.amp
            if (i == 0) path.moveTo(m.x(x), m.y(y)) else path.lineTo(m.x(x), m.y(y))
        }
        drawPath(
            path = path,
            color = Color(0xFF33FFB0).copy(alpha = wv.a),
            style = Stroke(width = scaledStroke(m.s(wv.sw), 0.45f), cap = StrokeCap.Round),
        )
    }
    drawCircle(color = Color(0xAD33FFB0), radius = m.s(3.5f), center = center)
}

// 19. Fresh Picks (balanced): Option C (Radar Ping & Blip Echo)
private fun DrawScope.drawAnimRollingRadar(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val cx = m.x(204f)
    val cy = m.y(94f)
    val center = Offset(cx, cy)
    val blipX = 234f
    val blipY = 74f
    val blipAng = atan2(blipY - 94f, blipX - 204f)
    val period = 9.0f
    val phaseOffset = 0.04f
    val sweepAng = blipAng + (t / period + phaseOffset) * TWO_PI

    val wedgeSpan = 0.85f
    val steps = 16
    val r46 = m.s(46f)
    val wedgeTL = Offset(cx - r46, cy - r46)
    val wedgeSz = Size(r46 * 2f, r46 * 2f)
    for (i in 0 until steps) {
        val f = (i + 1f) / steps
        val a0 = sweepAng - wedgeSpan * (1f - i.toFloat() / steps)
        val a1 = sweepAng - wedgeSpan * (1f - (i + 1f) / steps) + 0.01f
        drawArc(
            color = Color(0xFF33FFB0).copy(alpha = (0.11f * f.pow(2.2f)).coerceIn(0f, 1f)),
            startAngle = radToDeg(a0),
            sweepAngle = radToDeg(a1 - a0),
            useCenter = true,
            topLeft = wedgeTL,
            size = wedgeSz,
        )
    }

    drawCircle(color = Color(0x4DF472F4), radius = m.s(22f), center = center, style = Stroke(width = scaledStroke(m.s(1.1f), 0.45f)))
    drawCircle(
        color = Color(0x33F472F4),
        radius = m.s(42f),
        center = center,
        style = Stroke(width = scaledStroke(m.s(1f), 0.45f), pathEffect = cache.dashEffect),
    )
    drawCircle(color = Color(0x21F472F4), radius = m.s(64f), center = center, style = Stroke(width = scaledStroke(m.s(0.9f), 0.45f)))

    drawLine(
        color = Color(0x7A33FFB0),
        start = center,
        end = Offset(cx + cos(sweepAng) * r46, cy + sin(sweepAng) * r46),
        strokeWidth = scaledStroke(m.s(1.2f), 0.50f),
        cap = StrokeCap.Round,
    )

    val sincePass = fract(t / period + phaseOffset)
    val phosphor = smoothstep(0f, 0.035f, sincePass) * exp(-sincePass * 4.2f)
    val blipCenter = m.pt(blipX, blipY)

    if (sincePass < 0.48f) {
        val eu = sincePass / 0.48f
        val er = 2.5f + 14f * eu.pow(0.65f)
        val ea = 0.45f * smoothstep(0f, 0.08f, eu) * (1f - eu).pow(1.9f)
        if (ea > 0.004f) {
            drawCircle(
                color = Color(0xFFF472F4).copy(alpha = ea.coerceIn(0f, 1f)),
                radius = m.s(er),
                center = blipCenter,
                style = Stroke(width = scaledStroke(m.s(0.95f), 0.45f)),
            )
        }
    }

    if (phosphor > 0.02f) {
        cache.radarBlipHaloBrush?.let { halo ->
            drawCircle(
                brush = halo,
                radius = m.s(10f).coerceAtLeast(1f),
                center = blipCenter,
                alpha = phosphor.coerceIn(0f, 1f),
            )
        }
    }

    drawCircle(color = Color(0xB333FFB0), radius = m.s(3.2f), center = center)
    drawCircle(
        color = Color(0xFFF472F4).copy(alpha = (0.44f + 0.36f * phosphor).coerceIn(0f, 1f)),
        radius = m.s(2.0f + 0.55f * phosphor),
        center = blipCenter,
    )
}

// 20. Deep Cuts (adventurous): Option A (Astrolabe Ring Orbit)
private val DC_TICKS = arrayOf(
    floatArrayOf(202f, 38f, 202f, 44f),
    floatArrayOf(202f, 144f, 202f, 150f),
    floatArrayOf(146f, 94f, 152f, 94f),
    floatArrayOf(252f, 94f, 258f, 94f),
)

private fun DrawScope.drawAnimRollingDeepCuts(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val center = m.pt(202f, 94f)
    rotate(degrees = radToDeg(t * (TWO_PI / 36f)), pivot = center) {
        drawCircle(
            color = Color(0x33F0ABFC),
            radius = m.s(48f),
            center = center,
            style = Stroke(width = scaledStroke(m.s(1f), 0.45f), pathEffect = cache.dashEffect),
        )
    }
    drawCircle(color = Color(0x47F0ABFC), radius = m.s(28f), center = center, style = Stroke(width = scaledStroke(m.s(1f), 0.45f)))
    val tickW = scaledStroke(m.s(1f), 0.45f)
    for (tk in DC_TICKS) {
        drawLine(Color(0x57F0ABFC), m.pt(tk[0], tk[1]), m.pt(tk[2], tk[3]), strokeWidth = tickW, cap = StrokeCap.Round)
    }

    val star = cache.starPath ?: return
    val cyc = fract(t / 7.2f)
    if (cyc < 0.60f) {
        val u = cyc / 0.60f
        val env = smoothstep(0f, 0.16f, u) * (1f - smoothstep(0.84f, 1.0f, u))
        val gx = m.x(134f + u * 136f)
        val r = (240 + (255 - 240) * env).roundToInt().coerceIn(0, 255)
        val g = (171 + (242 - 171) * env).roundToInt().coerceIn(0, 255)
        val b = (252 + (255 - 252) * env).roundToInt().coerceIn(0, 255)
        val midCol = Color(r, g, b, ((0.42f + 0.34f * env).coerceIn(0f, 1f) * 255f).roundToInt())
        val baseCol = Color(0x6BF0ABFC)
        drawPath(
            path = star,
            brush = Brush.linearGradient(
                colorStops = arrayOf(0f to baseCol, 0.5f to midCol, 1f to baseCol),
                start = Offset(gx - m.s(20f), m.y(64f)),
                end = Offset(gx + m.s(20f), m.y(124f)),
            ),
        )
    } else {
        drawPath(path = star, color = Color(0x6BF0ABFC))
    }
}

// 21. Curated Mix Fallback: Option A (Orbiting Mint Satellite)
private fun DrawScope.drawAnimFallback(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val cx = m.x(154f)
    val cy = m.y(100f)
    val center = Offset(cx, cy)

    drawCircle(color = Color(0x47F472F4), radius = m.s(26f), center = center, style = Stroke(width = scaledStroke(m.s(1.1f), 0.45f)))
    drawCircle(
        color = Color(0x2EF472F4),
        radius = m.s(46f),
        center = center,
        style = Stroke(width = scaledStroke(m.s(1f), 0.45f), pathEffect = cache.dashEffect),
    )
    drawCircle(color = Color(0x1CF472F4), radius = m.s(66f), center = center, style = Stroke(width = scaledStroke(m.s(0.9f), 0.45f)))

    val starBreath = 0.12f * sin(t * 0.9f)
    cache.starPath?.let { star ->
        drawPath(path = star, color = Color(0xFFF5D0FE).copy(alpha = (0.56f + starBreath).coerceIn(0f, 1f)))
    }

    val baseAng = atan2(67f - 100f, 186f - 154f)
    val satAng = baseAng + t * (TWO_PI / 16f)
    val r46 = m.s(46f)
    val tl = Offset(cx - r46, cy - r46)
    val sz = Size(r46 * 2f, r46 * 2f)
    val steps = 12
    for (i in 0 until steps) {
        val f = (i + 1f) / steps
        val a0 = satAng - 0.72f * (1f - i.toFloat() / steps)
        val a1 = satAng - 0.72f * (1f - (i + 1f) / steps) + 0.01f
        drawArc(
            color = Color(0xFF33FFB0).copy(alpha = (0.45f * f * f).coerceIn(0f, 1f)),
            startAngle = radToDeg(a0),
            sweepAngle = radToDeg(a1 - a0),
            useCenter = false,
            topLeft = tl,
            size = sz,
            style = Stroke(width = scaledStroke(m.s(1.5f * f), 0.48f)),
        )
    }
    drawCircle(
        color = Color(0xAD33FFB0),
        radius = m.s(2.2f),
        center = Offset(cx + cos(satAng) * r46, cy + sin(satAng) * r46),
    )
}

// =========================================================================
// SEASONALS (13)
// =========================================================================

// 22. Christmas Mix (winter_holiday): Option B (Floating Holiday Bokeh)
private val WH_FLOATERS = arrayOf(
    floatArrayOf(110f, 0.30f, 5.5f, 22f, 0.62f),
    floatArrayOf(194f, 0.35f, 4.8f, 15f, 0.54f),
    floatArrayOf(132f, 0.68f, 6.0f, 11f, 0.40f),
)

private val WH_SPARKLES = arrayOf(
    Triple(102f, 0.78f, Color(0xFF6EE7B7)),
    Triple(204f, 0.20f, Color(0xFFFFD166)),
    Triple(128f, 0.48f, Color(0xFFFEF08A)),
)

private fun DrawScope.drawCachedHolidayBokeh(
    unitBrush: Brush,
    unitR: Float,
    cx: Float,
    cy: Float,
    radius: Float,
    alpha: Float,
) {
    if (alpha <= 0.004f || radius <= 0f) return
    val sc = radius / unitR
    translate(left = cx, top = cy) {
        scale(scaleX = sc, scaleY = sc, pivot = Offset.Zero) {
            drawCircle(brush = unitBrush, radius = unitR, center = Offset.Zero, alpha = alpha.coerceIn(0f, 1f))
        }
    }
}

private fun DrawScope.drawAnimWinterHoliday(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }

    val cx = m.x(156f)
    val cy = m.y(82f)
    val unitBrush = cache.holidayUnitBokehBrush
    val unitR = m.s(HOLIDAY_BOKEH_UNIT_R).coerceAtLeast(1f)
    if (unitBrush != null) {
        drawCachedHolidayBokeh(unitBrush, unitR, cx, cy, m.s(34f), 0.85f)
        for (fl in WH_FLOATERS) {
            val u = fract(fl[1] + t * fl[2] / 170f)
            val y = 175f - u * 165f
            val x = fl[0] + sin(t * 0.4f) * 7f
            drawCachedHolidayBokeh(unitBrush, unitR, m.x(x), m.y(y), m.s(fl[3]), fl[4] * sin(u * PI).toFloat())
        }
    }

    val cr = CornerRadius(m.s(0.7f), m.s(0.7f))
    cache.holidayVFlareBrush?.let { vb ->
        drawRoundRect(
            brush = vb,
            topLeft = Offset(m.x(155.3f), m.y(26f)),
            size = Size(scaledStroke(m.s(1.4f), 0.55f), m.y(138f) - m.y(26f)),
            cornerRadius = cr,
        )
    }
    cache.holidayHFlareBrush?.let { hb ->
        drawRoundRect(
            brush = hb,
            topLeft = Offset(m.x(106f), m.y(81.3f)),
            size = Size(m.x(206f) - m.x(106f), scaledStroke(m.s(1.4f), 0.55f)),
            cornerRadius = cr,
        )
    }
    val d = m.s(20f)
    val diagW = scaledStroke(m.s(0.9f), 0.45f)
    drawLine(Color(0x3DFEF08A), Offset(cx - d, cy - d), Offset(cx + d, cy + d), strokeWidth = diagW, cap = StrokeCap.Round)
    drawLine(Color(0x3DFEF08A), Offset(cx + d, cy - d), Offset(cx - d, cy + d), strokeWidth = diagW, cap = StrokeCap.Round)
    drawCircle(color = Color(0xF0FFFBEB), radius = m.s(3.2f), center = Offset(cx, cy))

    for ((sx, sp, scol) in WH_SPARKLES) {
        val u = fract(sp + t * 0.035f)
        val y = 168f - u * 145f
        val a = 0.58f * sin(u * PI).toFloat()
        if (a > 0.004f) {
            drawCircle(color = scol.copy(alpha = a.coerceIn(0f, 1f)), radius = m.s(1.5f), center = m.pt(sx, y))
        }
    }
}

// 23. New Year's Eve: Option C (Midnight Gala Searchlights + Cascading Willow Fireworks)
internal fun willowPointX(cx: Float, ang: Float, radius: Float, f: Float): Float =
    cx + cos(ang) * radius * f.pow(0.78f)

internal fun willowPointY(cy: Float, ang: Float, radius: Float, gravity: Float, f: Float): Float =
    cy + sin(ang) * radius * f.pow(0.78f) + gravity * f * f

private fun DrawScope.drawWillowBurstFast(
    m: ViewBoxMapper,
    tailPath: Path,
    headPath: Path,
    coreUnitBrush: Brush?,
    cx: Float,
    cy: Float,
    rayCount: Int,
    maxR: Float,
    grav: Float,
    primaryColor: Color,
    tipColor: Color,
    phaseU: Float,
) {
    val u = clamp01(phaseU)
    val grow = smoothstep(0f, 0.44f, u)
    val fade = smoothstep(0f, 0.08f, u) * (1f - smoothstep(0.44f, 1.0f, u)).pow(1.55f)
    if (fade <= 0.005f || grow <= 0.01f) return

    val coreR = m.s(maxR * (0.45f + 0.35f * grow)).coerceAtLeast(1f)
    val coreA = (0.34f * (1f - u).pow(1.2f) * fade).coerceIn(0f, 1f)
    if (coreA > 0.005f && coreUnitBrush != null) {
        val unitR = m.s(NYE_CORE_UNIT_R).coerceAtLeast(1f)
        val sc = coreR / unitR
        translate(left = m.x(cx), top = m.y(cy)) {
            scale(scaleX = sc, scaleY = sc, pivot = Offset.Zero) {
                drawCircle(brush = coreUnitBrush, radius = unitR, center = Offset.Zero, alpha = coreA)
            }
        }
    }

    val tailCol = primaryColor.copy(alpha = (0.42f * fade).coerceIn(0f, 1f))
    val headCol = tipColor.copy(alpha = (0.82f * fade).coerceIn(0f, 1f))
    val primaryStroke = Stroke(width = scaledStroke(m.s(1.25f), 0.48f), cap = StrokeCap.Round)
    val secondaryStroke = Stroke(width = scaledStroke(m.s(0.95f), 0.45f), cap = StrokeCap.Round)

    for (i in 0 until rayCount) {
        val ang = (i.toFloat() / rayCount) * TWO_PI + (i % 2) * 0.09f
        val rScale = if (i % 2 == 0) 1.0f else 0.72f
        val rayMaxR = maxR * rScale * (0.28f + 0.72f * grow)
        val rayGrav = grav * (0.40f + 0.95f * u)
        val tailF = maxOf(0.08f, u * 0.44f)
        val midF = tailF + (1.0f - tailF) * 0.55f

        tailPath.rewind()
        for (s in 0..5) {
            val f = tailF + (midF - tailF) * (s / 5f)
            val px = m.x(willowPointX(cx, ang, rayMaxR, f))
            val py = m.y(willowPointY(cy, ang, rayMaxR, rayGrav, f))
            if (s == 0) tailPath.moveTo(px, py) else tailPath.lineTo(px, py)
        }
        headPath.rewind()
        var ex = 0f
        var ey = 0f
        for (s in 0..5) {
            val f = midF + (1.0f - midF) * (s / 5f)
            ex = m.x(willowPointX(cx, ang, rayMaxR, f))
            ey = m.y(willowPointY(cy, ang, rayMaxR, rayGrav, f))
            if (s == 0) headPath.moveTo(ex, ey) else headPath.lineTo(ex, ey)
        }
        val stroke = if (i % 2 == 0) primaryStroke else secondaryStroke
        drawPath(path = tailPath, color = tailCol, style = stroke)
        drawPath(path = headPath, color = headCol, style = stroke)

        val tw = 0.78f + 0.22f * sin(u * 22f + i * 2.1f)
        drawCircle(
            color = Color(0xFFFFFBEB).copy(alpha = (0.78f * fade * tw).coerceIn(0f, 1f)),
            radius = m.s(if (i % 2 == 0) 1.45f else 1.05f),
            center = Offset(ex, ey),
        )
    }
}

private fun DrawScope.drawAnimNewYearsEve(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    cache.nyeHorizonBrush?.let { hb ->
        drawRect(brush = hb, topLeft = Offset(0f, m.y(145f)), size = Size(size.width, m.s(60f)))
    }

    val beamPath = scratch.pathA
    val len = m.s(210f).coerceAtLeast(1f)
    val hw = 0.13f
    val beamAngles = floatArrayOf(-1.18f + sin(t * 0.55f) * 0.24f, -1.96f + cos(t * 0.48f) * 0.24f)
    val beamXs = floatArrayOf(112f, 204f)
    for (k in 0 until 2) {
        val ox = m.x(beamXs[k])
        val oy = m.y(205f)
        val ang = beamAngles[k]
        val brush = cache.nyeSearchlightBrushes.getOrNull(k) ?: continue
        beamPath.rewind()
        beamPath.moveTo(ox, oy)
        beamPath.lineTo(ox + cos(ang - hw) * len, oy + sin(ang - hw) * len)
        beamPath.lineTo(ox + cos(ang + hw) * len, oy + sin(ang + hw) * len)
        beamPath.close()
        drawPath(path = beamPath, brush = brush)
    }

    val u1 = fract(t / 6.4f + 0.38f)
    val u2 = fract(t / 5.2f + 0.50f)
    drawWillowBurstFast(
        m, scratch.pathA, scratch.pathB, cache.nyeCoreGoldUnitBrush,
        168f, 76f, 14, 48f, 16f, Color(0xFFFDE047), Color(0xFFFFFBEB), u1,
    )
    drawWillowBurstFast(
        m, scratch.pathA, scratch.pathB, cache.nyeCoreMagentaUnitBrush,
        114f, 122f, 10, 30f, 11f, Color(0xFFF472F4), Color(0xFFFEF08A), u2,
    )
}

// 24. Cozy Winter: Option B (Nordic Aurora & Warm Ridge + Redesigned Static Art)
private val CW_SKY_DOTS = arrayOf(
    floatArrayOf(108f, 46f, 1.4f, 0.1f),
    floatArrayOf(156f, 34f, 1.7f, 0.42f),
    floatArrayOf(198f, 54f, 1.3f, 0.74f),
    floatArrayOf(132f, 74f, 1.1f, 0.88f),
)

internal fun DrawScope.drawCachedCozyWinterRidges(cache: MixSleeveSizeCache) {
    val m = cache.mapper
    cache.cozyLanternBrush?.let { lantern ->
        drawCircle(brush = lantern, radius = m.s(38f).coerceAtLeast(1f), center = m.pt(158f, 116f))
    }
    val farFill = cache.cozyFarFillPath
    val farFillBrush = cache.cozyFarFillBrush
    if (farFill != null && farFillBrush != null) {
        drawPath(path = farFill, brush = farFillBrush)
    }
    val farRim = cache.cozyFarRimPath
    val farRimBrush = cache.cozyFarRimBrush
    if (farRim != null && farRimBrush != null) {
        drawPath(path = farRim, brush = farRimBrush, style = Stroke(width = scaledStroke(m.s(1.1f), 0.48f)))
    }
    val nearFill = cache.cozyNearFillPath
    val nearFillBrush = cache.cozyNearFillBrush
    if (nearFill != null && nearFillBrush != null) {
        drawPath(path = nearFill, brush = nearFillBrush)
    }
    val nearRim = cache.cozyNearRimPath
    val nearRimBrush = cache.cozyNearRimBrush
    if (nearRim != null && nearRimBrush != null) {
        drawPath(path = nearRim, brush = nearRimBrush, style = Stroke(width = scaledStroke(m.s(1.0f), 0.45f)))
    }
}

private fun DrawScope.drawAnimCozyWinter(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }

    val aurora = scratch.pathA
    for (k in 0 until 2) {
        val brush = cache.cozyAuroraBrushes.getOrNull(k) ?: continue
        aurora.rewind()
        for (i in 0..44) {
            val u = i / 44f
            val x = 54f + u * 178f
            val env = sin(u * PI).toFloat()
            val y = 56f + k * 14f + sin(u * PI.toFloat() * 2.4f - t * (0.62f - k * 0.14f) + k * 1.4f) * 12f * env
            if (i == 0) aurora.moveTo(m.x(x), m.y(y)) else aurora.lineTo(m.x(x), m.y(y))
        }
        drawPath(path = aurora, brush = brush, style = Stroke(width = m.s(if (k == 0) 9f else 5f), cap = StrokeCap.Round))
    }

    drawCachedCozyWinterRidges(cache)

    for (d in CW_SKY_DOTS) {
        val tw = 0.7f + 0.3f * sin(t * 0.7f + d[3] * 9f)
        drawCircle(
            color = Color(0xFFE0F2FE).copy(alpha = (0.42f * tw).coerceIn(0f, 1f)),
            radius = m.s(d[2]),
            center = m.pt(d[0], d[1]),
        )
    }
}

// 25. Lunar New Year: Option C (Imperial Halo Ripple)
private fun DrawScope.drawAnimLunarNewYear(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val cx = m.x(154f)
    val cy = m.y(100f)
    val center = Offset(cx, cy)
    cache.lunarDiscBrush?.let { disc ->
        drawCircle(brush = disc, radius = m.s(34f).coerceAtLeast(1f), center = center)
    }

    drawCircle(color = Color(0x61FBBF24), radius = m.s(48f), center = center, style = Stroke(width = scaledStroke(m.s(1.2f), 0.48f)))
    val r64 = m.s(64f)
    val arcTL = Offset(cx - r64, cy - r64)
    val arcSz = Size(r64 * 2f, r64 * 2f)
    val arcStroke = Stroke(width = scaledStroke(m.s(1f), 0.45f), cap = StrokeCap.Round)
    val sweepDeg = radToDeg(1.52f)
    drawArc(Color(0x38FBBF24), radToDeg(PI.toFloat() - 0.76f), sweepDeg, false, arcTL, arcSz, style = arcStroke)
    drawArc(Color(0x38FBBF24), radToDeg(-0.76f), sweepDeg, false, arcTL, arcSz, style = arcStroke)

    val cordW = scaledStroke(m.s(1.1f), 0.45f)
    drawLine(Color(0x61FBBF24), m.pt(154f, 22f), m.pt(154f, 42f), strokeWidth = cordW, cap = StrokeCap.Round)
    drawLine(Color(0x6BFDA4AF), m.pt(154f, 158f), m.pt(154f, 178f), strokeWidth = cordW, cap = StrokeCap.Round)
    drawCircle(color = Color(0xADFDA4AF), radius = m.s(2.0f), center = m.pt(154f, 178f))

    val ripW = scaledStroke(m.s(1f), 0.45f)
    for (i in 0 until 2) {
        val u = fract(t / 5.4f + i * 0.5f)
        val r = 34f + 34f * u.pow(0.75f)
        val a = 0.26f * smoothstep(0f, 0.15f, u) * (1f - u).pow(1.85f)
        if (a > 0.004f) {
            drawCircle(
                color = Color(0xFFFDE68A).copy(alpha = a.coerceIn(0f, 1f)),
                radius = m.s(r),
                center = center,
                style = Stroke(width = ripW),
            )
        }
    }
}

// 26. Date Night (valentines): Option A (Synchronized Twin Orbits + Vesica Lens)
internal fun DrawScope.drawCachedValentinesVesicaAndRings(cache: MixSleeveSizeCache) {
    val m = cache.mapper
    val lx = m.x(136f)
    val rx = m.x(172f)
    val cy = m.y(100f)
    val rad = m.s(38f)

    val vesica = cache.valentinesVesicaPath
    val vesicaBrush = cache.valentinesVesicaBrush
    if (vesica != null && vesicaBrush != null) {
        drawPath(path = vesica, brush = vesicaBrush)
    }

    val ringStroke = Stroke(width = scaledStroke(m.s(1.15f), 0.48f))
    drawCircle(color = Color(0x6BF472B6), radius = rad, center = Offset(lx, cy), style = ringStroke)
    drawCircle(color = Color(0x61D8B4FE), radius = rad, center = Offset(rx, cy), style = ringStroke)
    drawCircle(
        color = Color(0x24FDE68A),
        radius = m.s(58f),
        center = Offset(m.x(154f), cy),
        style = Stroke(width = scaledStroke(m.s(0.85f), 0.45f)),
    )
}

private fun DrawScope.drawAnimValentines(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    drawCachedValentinesVesicaAndRings(cache)

    val lx = m.x(136f)
    val rx = m.x(172f)
    val cy = m.y(100f)
    val rad = m.s(38f)
    val angL = -0.9f + t * (TWO_PI / 14f)
    val angR = PI.toFloat() - 0.9f - t * (TWO_PI / 14f)

    val tlL = Offset(lx - rad, cy - rad)
    val tlR = Offset(rx - rad, cy - rad)
    val sz = Size(rad * 2f, rad * 2f)
    val steps = 14
    for (i in 0 until steps) {
        val f = (i + 1f) / steps
        val sw = scaledStroke(m.s(1.6f * f), 0.50f)
        val stroke = Stroke(width = sw, cap = StrokeCap.Round)
        val powF = f.pow(2.2f)

        val a0L = angL - 0.85f * (1f - i.toFloat() / steps)
        val a1L = angL - 0.85f * (1f - (i + 1f) / steps) + 0.01f
        drawArc(
            color = Color(0xFFFBCFE8).copy(alpha = (0.68f * powF).coerceIn(0f, 1f)),
            startAngle = radToDeg(a0L),
            sweepAngle = radToDeg(a1L - a0L),
            useCenter = false,
            topLeft = tlL,
            size = sz,
            style = stroke,
        )

        val a0R = angR + 0.85f * (1f - i.toFloat() / steps)
        val a1R = angR + 0.85f * (1f - (i + 1f) / steps) - 0.01f
        drawArc(
            color = Color(0xFFE9D5FF).copy(alpha = (0.62f * powF).coerceIn(0f, 1f)),
            startAngle = radToDeg(a1R),
            sweepAngle = radToDeg(a0R - a1R),
            useCenter = false,
            topLeft = tlR,
            size = sz,
            style = stroke,
        )
    }

    drawCircle(color = Color(0xE0FBCFE8), radius = m.s(2.4f), center = Offset(lx + cos(angL) * rad, cy + sin(angL) * rad))
    drawCircle(color = Color(0xD6E9D5FF), radius = m.s(2.2f), center = Offset(rx + cos(angR) * rad, cy + sin(angR) * rad))
}

// 27. Carnival Beats: Option C (Prism Diamond Drift)
private class CarnivalCurveSpec(
    val p0x: Float, val p0y: Float,
    val p1x: Float, val p1y: Float,
    val p2x: Float, val p2y: Float,
    val p3x: Float, val p3y: Float,
    val color: Color,
    val a: Float,
    val sw: Float,
    val ph: Float,
)

private val CRN_CURVES = arrayOf(
    CarnivalCurveSpec(48f, 154f, 98f, 102f, 152f, 128f, 226f, 48f, Color(0xFFFDE047), 0.44f, 1.5f, 0.0f),
    CarnivalCurveSpec(62f, 168f, 112f, 118f, 166f, 142f, 232f, 68f, Color(0xFF33FFB0), 0.36f, 1.3f, 0.33f),
    CarnivalCurveSpec(78f, 180f, 126f, 134f, 178f, 156f, 234f, 90f, Color(0xFFF472F4), 0.28f, 1.1f, 0.66f),
)

private fun sampleCubicX(c: CarnivalCurveSpec, u: Float): Float {
    val k = 1f - u
    return k * k * k * c.p0x + 3f * k * k * u * c.p1x + 3f * k * u * u * c.p2x + u * u * u * c.p3x
}

private fun sampleCubicY(c: CarnivalCurveSpec, u: Float): Float {
    val k = 1f - u
    return k * k * k * c.p0y + 3f * k * k * u * c.p1y + 3f * k * u * u * c.p2y + u * u * u * c.p3y
}

private class CarnivalDriftSpec(val u0: Float, val dy: Float, val color: Color, val s: Float)

private val CRN_DRIFT = arrayOf(
    CarnivalDriftSpec(0.1f, -16f, Color(0xFFFDE047), 3.0f),
    CarnivalDriftSpec(0.45f, 14f, Color(0xFF33FFB0), 2.6f),
    CarnivalDriftSpec(0.78f, -6f, Color(0xFFF472F4), 2.8f),
)

private fun DrawScope.drawAnimCarnival(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }

    val path = scratch.pathA
    for (cv in CRN_CURVES) {
        path.rewind()
        for (i in 0..40) {
            val u = i / 40f
            val x = sampleCubicX(cv, u)
            val env = sin(u * PI).toFloat()
            val y = sampleCubicY(cv, u) + sin(u * 9.5f - t * 1.2f + cv.ph * 6f) * 4.2f * env
            if (i == 0) path.moveTo(m.x(x), m.y(y)) else path.lineTo(m.x(x), m.y(y))
        }
        drawPath(
            path = path,
            color = cv.color.copy(alpha = cv.a),
            style = Stroke(width = scaledStroke(m.s(cv.sw), 0.48f), cap = StrokeCap.Round),
        )
    }

    drawDiamondInto(path, m, 142f, 64f, 7f, 8f, Color(0x8FFDE047))
    drawDiamondInto(path, m, 106f, 102f, 5f, 6f, Color(0x85F472F4))
    drawDiamondInto(path, m, 192f, 133f, 6f, 7f, Color(0x8033FFB0))

    val midCurve = CRN_CURVES[1]
    for (cf in CRN_DRIFT) {
        val u = fract(cf.u0 + t * 0.11f)
        val x = sampleCubicX(midCurve, u)
        val y = sampleCubicY(midCurve, u) + cf.dy
        val a = 0.48f * sin(u * PI).toFloat()
        if (a > 0.004f) {
            drawDiamondInto(path, m, x, y, cf.s, cf.s * 1.2f, cf.color.copy(alpha = a.coerceIn(0f, 1f)))
        }
    }
}

// 28. Celtic Folk (celtic_spring): Option A (Tangent-Continuous Triquetra Infinity Loop)
private val TRIQ_SEGS = arrayOf(
    floatArrayOf(154f, 100f, 130f, 74f, 154f, 48f),
    floatArrayOf(154f, 48f, 178f, 74f, 154f, 100f),
    floatArrayOf(154f, 100f, 143.5f, 133.8f, 109f, 126f),
    floatArrayOf(109f, 126f, 119.5f, 92.2f, 154f, 100f),
    floatArrayOf(154f, 100f, 188.5f, 92.2f, 199f, 126f),
    floatArrayOf(199f, 126f, 164.5f, 133.8f, 154f, 100f),
)

private fun sampleTriquetraX(u: Float): Float {
    val f = fract(u) * TRIQ_SEGS.size
    val idx = floor(f).toInt().coerceIn(0, TRIQ_SEGS.lastIndex)
    val seg = TRIQ_SEGS[idx]
    val s = f - idx
    val k = 1f - s
    return k * k * seg[0] + 2f * k * s * seg[2] + s * s * seg[4]
}

private fun sampleTriquetraY(u: Float): Float {
    val f = fract(u) * TRIQ_SEGS.size
    val idx = floor(f).toInt().coerceIn(0, TRIQ_SEGS.lastIndex)
    val seg = TRIQ_SEGS[idx]
    val s = f - idx
    val k = 1f - s
    return k * k * seg[1] + 2f * k * s * seg[3] + s * s * seg[5]
}

private fun DrawScope.drawAnimCelticSpring(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val center = m.pt(154f, 100f)
    drawCircle(color = Color(0x2E6EE7B7), radius = m.s(56f), center = center, style = Stroke(width = scaledStroke(m.s(1f), 0.45f)))
    drawCircle(color = Color(0x4234D399), radius = m.s(26f), center = center, style = Stroke(width = scaledStroke(m.s(1.1f), 0.45f)))

    val lobeStroke = Stroke(width = scaledStroke(m.s(1.35f), 0.50f), join = StrokeJoin.Round)
    for (lobe in cache.celticLobePaths) {
        drawPath(path = lobe, color = Color(0x0F34D399))
        drawPath(path = lobe, color = Color(0x756EE7B7), style = lobeStroke)
    }

    val head = fract(0.82f + t / 6.8f)
    val trail = 0.28f
    val steps = 30
    for (i in 0 until steps) {
        val f = (i + 1f) / steps
        val u0 = head - trail * (1f - i.toFloat() / steps)
        val u1 = head - trail * (1f - (i + 1f) / steps)
        val taper = f.pow(1.8f) * smoothstep(1.0f, 0.90f, f)
        drawLine(
            color = Color(0xFFA7F3D0).copy(alpha = (0.84f * f.pow(1.9f)).coerceIn(0f, 1f)),
            start = m.pt(sampleTriquetraX(u0), sampleTriquetraY(u0)),
            end = m.pt(sampleTriquetraX(u1), sampleTriquetraY(u1)),
            strokeWidth = scaledStroke(m.s(1.3f + 1.3f * taper), 0.50f),
            cap = StrokeCap.Round,
        )
    }

    drawCircle(color = Color(0xB8A7F3D0), radius = m.s(3.0f), center = center)
}

// 29. Spring Awakening: Option A (Falling Sakura Petals + Redesigned Sakura Bough & 3 Blooms)
private val SPRING_LEAF_SPECS = arrayOf(
    floatArrayOf(196f, 62f, 0.55f, 0.95f, 1.0f),
    floatArrayOf(148f, 102f, -0.75f, 0.82f, 0.9f),
    floatArrayOf(178f, 86f, 2.25f, 0.72f, 0.85f),
)

private val SPRING_BLOOMS = arrayOf(
    floatArrayOf(172f, 78f, 1.05f, 0.18f),
    floatArrayOf(126f, 118f, 0.72f, 0.72f),
    floatArrayOf(206f, 118f, 0.58f, -0.35f),
)

private val SPRING_FALLING_PETALS = arrayOf(
    floatArrayOf(186f, 56f, 0.06f, 1.05f, 0.068f, 0.75f),
    floatArrayOf(218f, 94f, 0.28f, 0.85f, 0.058f, -0.62f),
    floatArrayOf(158f, 42f, 0.52f, 0.92f, 0.064f, 0.88f),
    floatArrayOf(202f, 118f, 0.74f, 0.78f, 0.055f, -0.70f),
    floatArrayOf(142f, 82f, 0.91f, 0.80f, 0.062f, 0.60f),
)

internal fun DrawScope.drawCachedSpringBoughAndLeaves(cache: MixSleeveSizeCache) {
    val m = cache.mapper
    val brGrad = cache.springBoughBrush ?: return
    cache.springBoughPath?.let { bough ->
        drawPath(path = bough, brush = brGrad, style = Stroke(width = scaledStroke(m.s(1.35f), 0.50f), cap = StrokeCap.Round))
    }
    cache.springTwigPath?.let { twig ->
        drawPath(path = twig, brush = brGrad, style = Stroke(width = scaledStroke(m.s(0.95f), 0.45f), cap = StrokeCap.Round))
    }
    for (idx in SPRING_LEAF_SPECS.indices) {
        val spec = SPRING_LEAF_SPECS[idx]
        val leafPath = cache.springLeafPaths.getOrNull(idx) ?: continue
        val s = m.s(spec[3])
        val alpha = spec[4]
        translate(left = m.x(spec[0]), top = m.y(spec[1])) {
            rotate(degrees = radToDeg(spec[2]), pivot = Offset.Zero) {
                drawPath(path = leafPath, color = Color(0xFF6EE7B7).copy(alpha = (0.14f * alpha).coerceIn(0f, 1f)))
                drawPath(
                    path = leafPath,
                    color = Color(0xFFA7F3D0).copy(alpha = (0.32f * alpha).coerceIn(0f, 1f)),
                    style = Stroke(width = scaledStroke(0.85f * s, 0.45f)),
                )
            }
        }
    }
}

internal fun DrawScope.drawCachedSakuraBloom(
    cache: MixSleeveSizeCache,
    cx: Float,
    cy: Float,
    bloomScale: Float,
    rotRad: Float,
) {
    val m = cache.mapper
    val unitS = m.s(1f).coerceAtLeast(0.5f)
    val haloBrush = cache.springBloomHaloUnitBrush ?: return
    val petalBrush = cache.springBloomPetalUnitBrush ?: return
    val petalPath = cache.springBloomPetalUnitPath ?: return
    val petalStroke = Stroke(width = scaledStroke(0.85f * unitS, 0.45f))

    translate(left = m.x(cx), top = m.y(cy)) {
        scale(scaleX = bloomScale, scaleY = bloomScale, pivot = Offset.Zero) {
            rotate(degrees = radToDeg(rotRad), pivot = Offset.Zero) {
                drawCircle(brush = haloBrush, radius = 26f * unitS, center = Offset.Zero)
                for (i in 0 until 5) {
                    rotate(degrees = i * 72f, pivot = Offset.Zero) {
                        drawPath(path = petalPath, brush = petalBrush)
                        drawPath(path = petalPath, color = Color(0x4DFBCFE8), style = petalStroke)
                    }
                }
                drawCircle(color = Color(0x9EFEF08A), radius = 2.3f * unitS, center = Offset.Zero)
                for (i in 0 until 5) {
                    val a = (i / 5f) * TWO_PI + 0.3f
                    drawCircle(
                        color = Color(0x7AFEF9C3),
                        radius = 0.85f * unitS,
                        center = Offset(cos(a) * 4.4f * unitS, sin(a) * 4.4f * unitS),
                    )
                }
            }
        }
    }
}

private fun DrawScope.drawAnimSpring(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    drawCachedSpringBoughAndLeaves(cache)

    for (b in SPRING_BLOOMS) {
        val dir = if (b[2] > 0.8f) 1f else -1f
        val gentleRot = b[3] + t * 0.028f * dir
        drawCachedSakuraBloom(cache, b[0], b[1], b[2], gentleRot)
    }

    val petal = scratch.pathA
    for (pt in SPRING_FALLING_PETALS) {
        val u = fract(pt[2] + t * pt[4])
        val x = pt[0] - u * 118f
        val y = pt[1] + u * 86f + sin(u * 5.2f + pt[2] * 11f) * 10f
        val env = sin(u * PI).toFloat().coerceAtLeast(0f).pow(0.7f)
        val alpha = 0.58f * env
        if (alpha > 0.005f) {
            val s = m.s(pt[3])
            petal.rewind()
            petal.moveTo(0f, 4.5f * s)
            petal.cubicTo(-4.5f * s, 1f * s, -5f * s, -4.5f * s, -1.2f * s, -5.5f * s)
            petal.lineTo(0f, -4.0f * s)
            petal.lineTo(1.2f * s, -5.5f * s)
            petal.cubicTo(5f * s, -4.5f * s, 4.5f * s, 1f * s, 0f, 4.5f * s)
            petal.close()
            translate(left = m.x(x), top = m.y(y)) {
                rotate(degrees = radToDeg(t * pt[5] + pt[2] * 9f), pivot = Offset.Zero) {
                    drawPath(path = petal, color = Color(0xFFFBCFE8).copy(alpha = alpha.coerceIn(0f, 1f)))
                }
            }
        }
    }
}

// 30. Summer Anthems: Option B (Golden Coast Haze)
private class SummerBarSpec(
    val x: Float,
    val y: Float,
    val bw: Float,
    val bh: Float,
    val color: Color,
    val a: Float,
    val ph: Float,
    val spd: Float,
)

private val ANIM_SUMMER_BARS = arrayOf(
    SummerBarSpec(66f, 128f, 156f, 1.3f, Color(0xFFFED7AA), 0.44f, 0.0f, 0.95f),
    SummerBarSpec(94f, 140f, 120f, 1.3f, Color(0xFFFDBA74), 0.34f, 1.1f, 0.82f),
    SummerBarSpec(112f, 151f, 84f, 1.2f, Color(0xFFFDBA74), 0.26f, 2.2f, 0.72f),
    SummerBarSpec(128f, 162f, 52f, 1.1f, Color(0xFFFDE047), 0.18f, 3.3f, 0.64f),
    SummerBarSpec(140f, 173f, 28f, 1.0f, Color(0xFFFDE047), 0.12f, 4.4f, 0.56f),
)

private fun DrawScope.drawAnimSummer(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    val breath = 0.05f * sin(t * 0.65f)
    cache.ambientGlow?.let { glow ->
        drawRect(brush = glow, alpha = ((0.30f + breath) / 0.30f).coerceIn(0.6f, 1f))
    }
    val sunCenter = m.pt(154f, 82f)
    cache.summerSunBrush?.let { sunBrush ->
        drawCircle(brush = sunBrush, radius = m.s(34f), center = sunCenter)
    }
    drawCircle(
        color = Color(0xFFFED7AA).copy(alpha = (0.20f + breath * 1.4f).coerceIn(0f, 1f)),
        radius = m.s(43f + 2f * sin(t * 0.65f)),
        center = sunCenter,
        style = Stroke(width = scaledStroke(m.s(1f), 0.45f)),
    )

    val cr = CornerRadius(m.s(0.6f), m.s(0.6f))
    for (b in ANIM_SUMMER_BARS) {
        val shift = sin(t * 0.55f - b.ph) * 2.5f
        val c = 0.25f + 0.50f * (0.5f + 0.5f * sin(t * b.spd * 1.1f - b.ph))
        val p0 = (c - 0.26f).coerceIn(0.001f, 0.997f)
        val p1 = c.coerceIn(p0 + 0.001f, 0.998f)
        val p2 = (c + 0.26f).coerceIn(p1 + 0.001f, 0.999f)
        val x0 = m.x(b.x + shift)
        val x1 = m.x(b.x + shift + b.bw)
        drawRoundRect(
            brush = Brush.horizontalGradient(
                colorStops = arrayOf(
                    0f to b.color.copy(alpha = (b.a * 0.25f).coerceIn(0f, 1f)),
                    p0 to b.color.copy(alpha = (b.a * 0.72f).coerceIn(0f, 1f)),
                    p1 to Color(0xFFFFFBEB).copy(alpha = minOf(0.88f, b.a * 1.75f)),
                    p2 to b.color.copy(alpha = (b.a * 0.72f).coerceIn(0f, 1f)),
                    1f to b.color.copy(alpha = (b.a * 0.25f).coerceIn(0f, 1f)),
                ),
                startX = x0,
                endX = x1,
            ),
            topLeft = Offset(x0, m.y(b.y)),
            size = Size(x1 - x0, scaledStroke(m.s(b.bh), 0.55f)),
            cornerRadius = cr,
        )
    }
}

// 31. Midsummer Solstice: Option C (Zenith Solar Pulse)
private fun DrawScope.drawAnimSummerSolstice(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val center = m.pt(154f, 100f)
    val tilt = (-22.0 * PI / 180.0).toFloat()

    rotate(degrees = radToDeg(t * (TWO_PI / 62f)), pivot = center) {
        drawCircle(
            color = Color(0x5CFDE047),
            radius = m.s(48f),
            center = center,
            style = Stroke(width = scaledStroke(m.s(2.2f), 0.60f), pathEffect = cache.dashEffect),
        )
    }
    drawCircle(color = Color(0x47FEF08A), radius = m.s(28f), center = center, style = Stroke(width = scaledStroke(m.s(1f), 0.45f)))

    val u = fract(t / 5.4f + 0.28f)
    val pulseR = 13f + 42f * u.pow(0.72f)
    val pulseA = 0.24f * smoothstep(0f, 0.14f, u) * (1f - u).pow(1.9f)
    if (pulseA > 0.004f) {
        drawCircle(
            color = Color(0xFFFEF08A).copy(alpha = pulseA.coerceIn(0f, 1f)),
            radius = m.s(pulseR),
            center = center,
            style = Stroke(width = scaledStroke(m.s(1f), 0.45f)),
        )
    }

    val orbitRx = m.s(68f)
    val orbitRy = m.s(20f)
    rotate(degrees = -22f, pivot = center) {
        drawOval(
            color = Color(0x5CF9A8D4),
            topLeft = Offset(center.x - orbitRx, center.y - orbitRy),
            size = Size(orbitRx * 2f, orbitRy * 2f),
            style = Stroke(width = scaledStroke(m.s(1.1f), 0.48f)),
        )
    }

    val orbAng = 0.65f + t * (TWO_PI / 14f)
    val ex = cos(orbAng) * 68f
    val ey = sin(orbAng) * 20f
    val px = 154f + ex * cos(tilt) - ey * sin(tilt)
    val py = 100f + ex * sin(tilt) + ey * cos(tilt)
    val inFront = sin(orbAng) >= 0f

    val drawSunCore = {
        drawCircle(color = Color(0x4DFEF08A), radius = m.s(13f), center = center)
        drawCircle(color = Color(0xC7FFFBEB), radius = m.s(5.2f), center = center)
    }
    val drawPlanet = {
        drawCircle(
            color = Color(0xFFFDE047).copy(alpha = if (inFront) 0.88f else 0.44f),
            radius = m.s(2.4f * (if (inFront) 1.08f else 0.85f)),
            center = m.pt(px, py),
        )
    }
    if (inFront) {
        drawSunCore()
        drawPlanet()
    } else {
        drawPlanet()
        drawSunCore()
    }
}

// 32. Late Summer Reset: Option B (Horizon Breathe & Arcs)
private fun DrawScope.drawAnimLateSummerReset(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val cx = m.x(154f)
    val cy = m.y(106f)
    val r36 = m.s(36f)
    val domeTL = Offset(cx - r36, cy - r36)
    val domeSz = Size(r36 * 2f, r36 * 2f)

    cache.lateSummerDomeBrush?.let { domeBrush ->
        drawArc(
            brush = domeBrush,
            startAngle = 180f,
            sweepAngle = 180f,
            useCenter = true,
            topLeft = domeTL,
            size = domeSz,
        )
    }

    for (i in 0 until 2) {
        val u = fract(t / 5.8f + i * 0.5f)
        val r = m.s(36f + 38f * u.pow(0.75f))
        val a = 0.28f * smoothstep(0f, 0.14f, u) * (1f - u).pow(1.85f)
        if (a > 0.004f) {
            drawArc(
                color = Color(0xFFF0ABFC).copy(alpha = a.coerceIn(0f, 1f)),
                startAngle = 180f,
                sweepAngle = 180f,
                useCenter = false,
                topLeft = Offset(cx - r, cy - r),
                size = Size(r * 2f, r * 2f),
                style = Stroke(width = scaledStroke(m.s(1.0f), 0.45f)),
            )
        }
    }

    drawArc(
        color = Color(0x47FDBA74),
        startAngle = 0f,
        sweepAngle = 180f,
        useCenter = false,
        topLeft = domeTL,
        size = domeSz,
        style = Stroke(width = scaledStroke(m.s(1.1f), 0.48f), pathEffect = cache.dashEffect),
    )

    val baseW = scaledStroke(m.s(1.1f), 0.48f)
    drawLine(Color(0x57F0ABFC), Offset(m.x(58f), cy), Offset(m.x(222f), cy), strokeWidth = baseW, cap = StrokeCap.Round)

    val u = fract(t / 5.8f + 0.35f)
    val spread = 8f + 76f * u.pow(0.72f)
    val env = smoothstep(0f, 0.15f, u) * (1f - u).pow(1.6f)
    if (env > 0.01f) {
        val gStartX = m.x(154f - spread)
        val gEndX = m.x(154f + spread)
        drawLine(
            brush = Brush.horizontalGradient(
                colorStops = arrayOf(
                    0f to Color.Transparent,
                    0.25f to Color(0xFFFED7AA).copy(alpha = (0.65f * env).coerceIn(0f, 1f)),
                    0.50f to Color(0xFFF0ABFC).copy(alpha = (0.35f * env).coerceIn(0f, 1f)),
                    0.75f to Color(0xFFFED7AA).copy(alpha = (0.65f * env).coerceIn(0f, 1f)),
                    1f to Color.Transparent,
                ),
                startX = gStartX,
                endX = gEndX,
            ),
            start = Offset(m.x(maxOf(58f, 154f - spread)), cy),
            end = Offset(m.x(minOf(222f, 154f + spread)), cy),
            strokeWidth = scaledStroke(m.s(1.5f), 0.55f),
            cap = StrokeCap.Round,
        )
    }

    val subW = scaledStroke(m.s(1.0f), 0.45f)
    drawLine(Color(0x2EF0ABFC), m.pt(94f, 152f), m.pt(214f, 152f), strokeWidth = subW, cap = StrokeCap.Round)
    drawLine(Color(0x24FDBA74), m.pt(118f, 166f), m.pt(190f, 166f), strokeWidth = subW, cap = StrokeCap.Round)
}

// 33. Autumn Sessions: Option A (Breeze Curve Drift)
private class AutumnLeafSpec(
    val rot: Float,
    val sc: Float,
    val fillCol: Color,
    val fillA: Float,
    val strokeCol: Color,
    val strokeA: Float,
    val spineCol: Color,
    val spineA: Float,
    val ph: Float,
    val dy: Float,
)

private val AUTUMN_LEAVES = arrayOf(
    AutumnLeafSpec(-24f, 1.0f, Color(0xFFFBBF24), 0.16f, Color(0xFFFBBF24), 0.54f, Color(0xFFFDE68A), 0.40f, 0.31f, -20.4f),
    AutumnLeafSpec(16f, 0.76f, Color(0xFFFB923C), 0.13f, Color(0xFFFDBA74), 0.44f, Color(0xFFFED7AA), 0.32f, 0.57f, -8.0f),
    AutumnLeafSpec(-38f, 0.56f, Color(0xFFF59E0B), 0.12f, Color(0xFFFBBF24), 0.36f, Color(0xFFFDE68A), 0.26f, 0.16f, 38.0f),
)

private fun sampleBreezeX(u: Float): Float {
    val k = 1f - u
    return k * k * 48f + 2f * k * u * 132f + u * u * 226f
}

private fun sampleBreezeY(u: Float): Float {
    val k = 1f - u
    return k * k * 156f + 2f * k * u * 126f + u * u * 62f
}

private fun DrawScope.drawAnimAutumn(
    cache: MixSleeveSizeCache,
    t: Float,
    scratch: MixSleeveAnimScratch,
) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    cache.autumnBreezePath?.let { breeze ->
        drawPath(path = breeze, color = Color(0x33FBBF24), style = Stroke(width = scaledStroke(m.s(1f), 0.45f), cap = StrokeCap.Round))
    }

    val leafPath = scratch.pathA
    for (l in AUTUMN_LEAVES) {
        val u = fract(l.ph + t * 0.068f)
        val bu = 1f - u
        val bx = sampleBreezeX(bu)
        val sway = (sin(t * 0.6f + l.ph * 8f) - sin(l.ph * 8f)) * 5f
        val by = sampleBreezeY(bu) + l.dy + sway
        val env = smoothstep(0.0f, 0.14f, u) * (1f - smoothstep(0.86f, 1.0f, u))
        val strokeA = l.strokeA * env
        if (strokeA <= 0.004f) continue
        val rotDeg = l.rot + t * (10f + l.sc * 6f) * (if (l.rot < 0f) -1f else 1f)
        val s = m.s(l.sc)

        leafPath.rewind()
        leafPath.moveTo(0f, -24f * s)
        leafPath.lineTo(13f * s, 0f)
        leafPath.lineTo(0f, 24f * s)
        leafPath.lineTo(-13f * s, 0f)
        leafPath.close()

        translate(left = m.x(bx), top = m.y(by)) {
            rotate(degrees = rotDeg, pivot = Offset.Zero) {
                drawPath(path = leafPath, color = l.fillCol.copy(alpha = (l.fillA * env).coerceIn(0f, 1f)))
                drawPath(
                    path = leafPath,
                    color = l.strokeCol.copy(alpha = strokeA.coerceIn(0f, 1f)),
                    style = Stroke(width = scaledStroke(1.1f * s, 0.45f)),
                )
                drawLine(
                    color = l.spineCol.copy(alpha = (l.spineA * env).coerceIn(0f, 1f)),
                    start = Offset(0f, -24f * s),
                    end = Offset(0f, 24f * s),
                    strokeWidth = scaledStroke(0.9f * s, 0.45f),
                )
            }
        }
    }
}

// 34. Darkwave Halloween: Option C (Nocturnal Eclipse Embers)
private class HalloweenEmberSpec(val x: Float, val p: Float, val color: Color, val r: Float)

private val HALLOWEEN_EMBERS = arrayOf(
    HalloweenEmberSpec(112f, 0.12f, Color(0xFFFB923C), 1.2f),
    HalloweenEmberSpec(196f, 0.44f, Color(0xFFC084FC), 1.3f),
    HalloweenEmberSpec(142f, 0.76f, Color(0xFFFED7AA), 1.1f),
    HalloweenEmberSpec(178f, 0.28f, Color(0xFFF97316), 1.1f),
)

private fun DrawScope.drawAnimHalloween(cache: MixSleeveSizeCache, t: Float) {
    val m = cache.mapper
    cache.ambientGlow?.let { drawRect(brush = it) }
    val center = m.pt(156f, 98f)
    val breath = 0.08f * sin(t * 0.75f)
    cache.halloweenCoronaBrush?.let { corona ->
        drawCircle(
            brush = corona,
            radius = m.s(56f).coerceAtLeast(1f),
            center = center,
            alpha = ((0.52f + breath) / 0.60f).coerceIn(0.65f, 1f),
        )
    }

    drawCircle(color = Color(0x3DF97316), radius = m.s(34f), center = center, style = Stroke(width = m.s(4f)))
    drawCircle(color = Color(0xB8FB923C), radius = m.s(32f), center = center, style = Stroke(width = scaledStroke(m.s(1.5f), 0.55f)))
    drawCircle(color = Color(0xFF160822), radius = m.s(30f), center = m.pt(161f, 95f))

    val tw = 0.72f + 0.28f * sin(t * 0.85f)
    drawCircle(color = Color(0xFFC084FC).copy(alpha = (0.48f * tw).coerceIn(0f, 1f)), radius = m.s(1.5f), center = m.pt(104f, 60f))
    drawCircle(color = Color(0xFFFB923C).copy(alpha = (0.50f * (1.5f - tw * 0.5f)).coerceIn(0f, 1f)), radius = m.s(1.4f), center = m.pt(206f, 138f))

    for (e in HALLOWEEN_EMBERS) {
        val u = fract(e.p + t * 0.055f)
        val y = 172f - u * 145f
        val x = e.x + sin(t * 0.45f + e.p * 9f) * 6f
        val a = 0.48f * sin(u * PI).toFloat()
        if (a > 0.004f) {
            drawCircle(color = e.color.copy(alpha = a.coerceIn(0f, 1f)), radius = m.s(e.r), center = m.pt(x, y))
        }
    }
}
