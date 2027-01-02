package org.soulbeet.app.ui.components

import android.graphics.Bitmap
import android.graphics.Canvas
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class SleeveMotionTest {
    @Test
    fun playlistAndPlaybackKeepEachNumberedSleeveDistinct() {
        assertFalse(isActiveMixSlug("mix.custom.deep_focus", "focus"))
        assertFalse(isActiveMixSlug("mix.custom.focus_flow", "focus"))
        for (number in 1..6) {
            val server = "mix.taste_island.core.$number"
            val short = "taste_island_core_$number"
            assertTrue(server, resolvePlaylistSleeveSlug(server, "moment") == short)
            assertTrue(server, isActiveMixSlug(server, short))
            assertFalse(server, isActiveMixSlug(server, "taste_island_core_${number + 1}"))
            assertTrue(server, resolvePlaylistSleeveSlug(server, "user") == null)
        }
    }

    @Test
    fun eachIllustrationMovesAndLoopsWithinTwelveSeconds() {
        val assets = RuntimeEnvironment.getApplication().assets
        val names = listOf("late_night", "sunny_day", "focus", "deep_cuts", "drive", "rainy_day") +
            (1..6).map { "taste_island_core_$it" }
        for (name in names) {
            val layers = assets.open("$name.json").bufferedReader().use { sleeveLayers(it.readText()) }
            fun frame(seconds: Double): Bitmap {
                val bitmap = Bitmap.createBitmap(180, 104, Bitmap.Config.ARGB_8888)
                val canvas = Canvas(bitmap)
                canvas.translate(0f, -8f)
                canvas.scale(0.3f, 0.3f)
                layers.forEach { it.paint(canvas, seconds) }
                return bitmap
            }
            val first = frame(0.25)
            assertFalse(name, first.sameAs(frame(1.0)))
            assertTrue(name, first.sameAs(frame(12.25)))
        }
    }
}
