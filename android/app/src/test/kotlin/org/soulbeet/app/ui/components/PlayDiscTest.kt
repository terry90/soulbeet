package org.soulbeet.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PixelMap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertWidthIsEqualTo
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.draw
import kotlin.math.abs

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class PlayDiscTest {
    @get:Rule val compose = createComposeRule()

    private lateinit var colors: SoulbeetColors

    private fun PixelMap.near(color: Color): Int = (0 until height).sumOf { y ->
        (0 until width).count { x ->
            val drawn = this[x, y]
            abs(drawn.red - color.red) + abs(drawn.green - color.green) + abs(drawn.blue - color.blue) < 0.03f
        }
    }

    /** The color at the left side of the disc, where no sign is, and at its middle. */
    private fun drawn(tag: String): Pair<Color, PixelMap> {
        val pixels = compose.draw(compose.onNodeWithTag(tag)).asImageBitmap().toPixelMap()
        return pixels[4, pixels.height / 2] to pixels
    }

    private fun assertColor(what: String, expected: Color, found: Color) {
        assertEquals("$what red", expected.red, found.red, 0.02f)
        assertEquals("$what green", expected.green, found.green, 0.02f)
        assertEquals("$what blue", expected.blue, found.blue, 0.02f)
    }

    @Test
    fun aBrowsingButtonIsQuietEvenOverBrightArtworkUntilItIsActive() {
        compose.setContent {
            SoulbeetTheme {
                colors = LocalSoulbeetColors.current
                Column(Modifier.background(colors.canvas)) {
                    for (size in listOf(PlaySize.ITEM, PlaySize.MINI)) Row {
                        for (sign in listOf(PlaySign.PLAY, PlaySign.PAUSE)) {
                            Box(Modifier.background(colors.canvas).testTag("$size $sign")) { PlayDisc(size, sign = sign) }
                        }
                        Box(Modifier.background(colors.canvas).testTag("$size aimed")) { PlayDisc(size, isAimedAt = true) }
                        Box(Modifier.background(colors.canvas).testTag("$size off")) { PlayDisc(size, isOff = true) }
                    }
                    Box(Modifier.background(Color.White).testTag("cover")) { PlayDisc(PlaySize.ITEM) }
                    Box(Modifier.background(colors.canvas).testTag("disabled")) { PlayDisc(PlaySize.ITEM, isAimedAt = true, isOff = true) }
                }
            }
        }
        fun assertDisc(tag: String, disc: Color, sign: Color) {
            val (side, pixels) = drawn(tag)
            assertColor(tag, disc.compositeOver(colors.canvas), side)
            assertTrue("$tag has its sign", pixels.near(sign.compositeOver(colors.canvas)) > 60)
        }
        for (tag in listOf("MINI PLAY", "MINI PAUSE", "MINI aimed", "ITEM PAUSE")) {
            assertDisc(tag, colors.leafSolid, colors.leafInk)
        }
        val neutral = Color(0xB30D091B)
        for (tag in listOf("ITEM PLAY", "ITEM aimed")) assertDisc(tag, neutral, Color(0xFFFFFBFF))
        assertColor("cover", neutral.compositeOver(Color.White), drawn("cover").first)
        assertTrue(drawn("cover").second.near(Color(0xFFFFFBFF)) > 60)
        assertColor("disabled", drawn("ITEM off").first, drawn("disabled").first)
        compose.onNodeWithTag("ITEM PLAY").assertWidthIsEqualTo(32.dp).assertHeightIsEqualTo(32.dp)
        assertColor("off", colors.leafSolid.copy(alpha = 0.4f).compositeOver(colors.canvas), drawn("MINI off").first)
    }

    @Test
    fun theTriangleLooksCenteredAndIsAsHighAsPause() {
        compose.setContent {
            SoulbeetTheme {
                colors = LocalSoulbeetColors.current
                Row(Modifier.background(colors.canvas)) {
                    for (sign in listOf(PlaySign.PLAY, PlaySign.PAUSE)) Box(Modifier.testTag(sign.name)) { PlayDisc(PlaySize.MINI, sign = sign) }
                }
            }
        }
        fun ink(tag: String): Triple<Float, Float, Int> {
            val pixels = drawn(tag).second
            val dark = (0 until pixels.height).flatMap { y -> (0 until pixels.width).filter { pixels[it, y].green < 0.4f }.map { it to y } }
                // Only the disc, not the corners around it.
                .filter { (x, y) -> (x - pixels.width / 2).let { it * it } + (y - pixels.height / 2).let { it * it } < (pixels.width / 3).let { it * it } }
            return Triple(
                dark.map { it.first + 0.5 }.average().toFloat() - pixels.width / 2f, dark.map { it.second + 0.5 }.average().toFloat() - pixels.height / 2f,
                dark.maxOf { it.second } - dark.minOf { it.second } + 1,
            )
        }
        val (across, down, high) = ink("PLAY")
        assertEquals("the weight of the triangle is in the middle", 0f, across, 0.65f)
        assertEquals(0f, down, 1f)
        assertEquals("both signs are equally high", ink("PAUSE").third.toFloat(), high.toFloat(), 2f)
    }

    @Test
    fun theButtonSaysWhatItShowsAndNothingMoves() {
        var playing by mutableStateOf(false)
        var loading by mutableStateOf(false)
        var enabled by mutableStateOf(true)
        var presses = 0
        compose.setContent {
            SoulbeetTheme {
                PlayButton(
                    playName("Slow Orbit", playing), PlaySize.ITEM, { presses++ }, Modifier.testTag("button"),
                    isPlaying = playing, isLoading = loading, enabled = enabled,
                )
            }
        }
        fun assertSays(name: String) {
            compose.onNodeWithContentDescription(name).assertWidthIsEqualTo(48.dp).assertHeightIsEqualTo(48.dp).performClick()
        }
        assertSays("Play Slow Orbit")
        playing = true
        assertSays("Pause · Slow Orbit")
        assertEquals(2, presses)
        playing = false
        loading = true
        assertSays("Play Slow Orbit")
        loading = false
        enabled = false
        compose.onNodeWithTag("button").assertIsNotEnabled()
        assertSays("Play Slow Orbit")
        assertEquals("nothing is pressed while it is off", 3, presses)
    }
}
