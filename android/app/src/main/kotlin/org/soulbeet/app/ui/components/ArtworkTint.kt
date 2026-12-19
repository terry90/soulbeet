package org.soulbeet.app.ui.components

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import androidx.compose.ui.graphics.Color
import kotlin.math.PI
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin

private const val SAMPLE_SIZE = 48
private const val HUES = 24

internal fun Bitmap.artworkTint(): Color? {
    // Keep hardware-backed covers eligible for Coil's memory cache. Only the sample needs CPU access.
    val source = if (config == Bitmap.Config.HARDWARE) {
        copy(Bitmap.Config.ARGB_8888, false) ?: return null
    } else {
        this
    }
    val side = minOf(width, height)
    val x = (width - side) / 2
    val y = (height - side) / 2
    val sample = Bitmap.createBitmap(SAMPLE_SIZE, SAMPLE_SIZE, Bitmap.Config.ARGB_8888)
    Canvas(sample).drawBitmap(
        source,
        Rect(x, y, x + side, y + side),
        Rect(0, 0, SAMPLE_SIZE, SAMPLE_SIZE),
        Paint(Paint.FILTER_BITMAP_FLAG),
    )
    val pixels = IntArray(SAMPLE_SIZE * SAMPLE_SIZE)
    sample.getPixels(pixels, 0, SAMPLE_SIZE, 0, 0, SAMPLE_SIZE, SAMPLE_SIZE)
    return dominantArtworkColor(pixels)
}

private class Swatch {
    var count = 0
    var weight = 0.0
    var red = 0
    var green = 0
    var blue = 0
}

internal fun dominantArtworkColor(pixels: IntArray): Color? {
    // Group light and dark shades separately so a vivid detail can stand out against a neutral cover.
    val swatches = Array(2 * HUES + 4) { Swatch() }
    for (pixel in pixels) {
        if (pixel ushr 24 < 128) continue
        val r = pixel ushr 16 and 255
        val g = pixel ushr 8 and 255
        val b = pixel and 255
        val high = maxOf(r, g, b)
        val low = minOf(r, g, b)
        val chroma = high - low
        val lightness = (high + low) / 2.0
        val bucket = if (chroma < 18) {
            2 * HUES + lightness.toInt() / 64
        } else {
            val hue = when (high) {
                r -> (g - b).toDouble() / chroma
                g -> 2.0 + (b - r).toDouble() / chroma
                else -> 4.0 + (r - g).toDouble() / chroma
            }
            val bin = ((hue * HUES / 6).roundToInt() + HUES) % HUES
            if (lightness > 170) bin + HUES else bin
        }
        val swatch = swatches[bucket]
        swatch.count++
        swatch.red += r
        swatch.green += g
        swatch.blue += b
        swatch.weight += (0.024 + (chroma / 100.0).pow(1.6)) * (0.36 + sin(lightness * PI / 255))
    }
    val best = swatches.maxBy { it.weight }
    if (best.count == 0) return null
    return Color(best.red / best.count, best.green / best.count, best.blue / best.count)
}
