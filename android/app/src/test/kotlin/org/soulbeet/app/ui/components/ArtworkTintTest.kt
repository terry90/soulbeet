package org.soulbeet.app.ui.components

import android.graphics.Bitmap
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.theme.soulbeetPaletteFor
import org.soulbeet.app.ui.MiniPlayerHighlightAlpha
import org.soulbeet.app.ui.miniPlayerGradient

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ArtworkTintTest {
    @Test
    fun artistTextRemainsReadableAcrossBrightAndDarkCovers() {
        val text = Color(0xFFEDE6F5)
        val highlight = Color.White.copy(alpha = MiniPlayerHighlightAlpha)
        for (oled in listOf(false, true)) {
            val palette = soulbeetPaletteFor(oled)
            val surface = if (oled) palette.surface else Color(0xFF1A102A)
            val grays = (0..255 step 5).map { Color(it, it, it) }
            for (cover in grays + listOf(Color.Yellow, Color.Green, Color.Cyan)) {
                for (stop in miniPlayerGradient(cover, surface, palette.canvas)) {
                    for (background in listOf(stop, highlight.compositeOver(stop))) {
                        assertTrue((text.luminance() + 0.05f) / (background.luminance() + 0.05f) >= 4.5f)
                    }
                }
            }
        }
    }

    @Test
    fun neutralCoversKeepTheirOwnShade() {
        for (shade in listOf(Color.Black, Color.Gray, Color.White)) {
            assertEquals(shade, dominantArtworkColor(IntArray(32) { shade.toArgb() }))
        }
    }

    @Test
    fun transparentPixelsDoNotColorThePlayer() {
        val pixels = IntArray(64) { 0x00ff0000 }
        assertNull(dominantArtworkColor(pixels))
        pixels[0] = Color.Blue.toArgb()
        assertEquals(Color.Blue, dominantArtworkColor(pixels))
    }

    @Test
    fun vividDetailsStandOutAgainstNeutralBackgrounds() {
        val amber = Color(0xFFFFB133)
        val pixels = IntArray(100) { if (it < 10) amber.toArgb() else Color.Black.toArgb() }
        assertEquals(amber, dominantArtworkColor(pixels))
        pixels.fill(Color.Cyan.toArgb(), 0, 10)
        assertEquals(Color.Cyan, dominantArtworkColor(pixels))
    }

    @Test
    fun samplingMatchesTheDisplayedSquareAndPreservesTheLoadedCover() {
        val pixels = IntArray(144 * 48) {
            if (it % 144 in 48..95) Color.Blue.toArgb() else Color.Red.toArgb()
        }
        val cover = Bitmap.createBitmap(pixels, 144, 48, Bitmap.Config.ARGB_8888)
        assertEquals(Color.Blue, cover.artworkTint())
        assertFalse(cover.isRecycled)
        assertEquals(Color.Red.toArgb(), cover.getPixel(0, 0))
    }
}
