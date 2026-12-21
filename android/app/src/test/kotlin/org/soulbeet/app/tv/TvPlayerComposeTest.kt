package org.soulbeet.app.tv

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.sampleTrack
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.media.MediaPlaybackUiState
import java.io.File

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w960dp-h540dp-land-xhdpi")
@OptIn(ExperimentalTestApi::class, ExperimentalComposeUiApi::class)
class TvPlayerComposeTest {
    @get:Rule val compose = createComposeRule()

    private val song = MediaPlaybackUiState(
        currentTrackId = "a", title = "Paper Lanterns", artist = "Static Harbor", album = "Glass Atlas",
        isPlaying = true, positionMs = 104_000L, durationMs = 274_000L, queueTrackIds = listOf("a", "b"),
    )
    private val state = mutableStateOf(
        AppUiState(
            playback = song,
            queueTracks = listOf(
                sampleTrack("a", song.title, song.artist),
                sampleTrack("b", "Quiet Antenna", "Vela Norte").copy(coverArtId = null),
            ),
        ),
    )
    private val actions = mutableListOf<String>()
    private lateinit var view: View

    private fun showPlayer() {
        compose.setContent {
            view = LocalView.current
            val input = LocalInputModeManager.current
            LaunchedEffect(Unit) { input.requestInputMode(InputMode.Keyboard) }
            SoulbeetTheme {
                Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                    TvPlayer(
                        state.value,
                        onPrevious = { actions += "previous" },
                        onToggle = { actions += "toggle" },
                        onNext = { actions += "next" },
                    )
                }
            }
        }
    }

    private fun capture(name: String) {
        val folder = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        val bitmap = compose.runOnIdle {
            Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888).also { view.draw(Canvas(it)) }
        }
        File(folder).mkdirs()
        File(folder, "android-tv-landscape-$name.png").outputStream().use {
            check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it))
        }
        bitmap.recycle()
    }

    @Test
    fun dpadStartsAtPauseAndPhoneUpdatesLeaveFocusOnTheChosenControl() {
        showPlayer()
        compose.onNodeWithText("Quiet Antenna", substring = true).assertIsDisplayed()
        compose.onNodeWithText("01:44").assertIsDisplayed()
        compose.onNodeWithText("04:34").assertIsDisplayed()
        val pause = compose.onNodeWithContentDescription("Pause")
        pause.assertIsFocused()
        capture("playing")
        pause.performKeyInput {
            pressKey(Key.DirectionCenter)
            pressKey(Key.DirectionRight)
        }
        val next = compose.onNodeWithContentDescription("Next track")
        next.assertIsFocused()
        compose.runOnIdle { state.value = state.value.copy(playback = song.copy(isPlaying = false)) }
        compose.onNodeWithContentDescription("Play").assertIsDisplayed()
        next.assertIsFocused().performKeyInput {
            pressKey(Key.DirectionCenter)
            pressKey(Key.DirectionLeft)
            pressKey(Key.DirectionLeft)
        }
        compose.onNodeWithContentDescription("Previous track").assertIsFocused().performKeyInput {
            pressKey(Key.DirectionCenter)
        }
        compose.runOnIdle { assertEquals(listOf("toggle", "next", "previous"), actions) }
    }

    @Test
    @Config(qualifiers = "en-w640dp-h360dp-land-mdpi")
    fun longNamesAndLargeTextKeepTheWholeTransportVisible() {
        RuntimeEnvironment.setFontScale(1.5f)
        state.value = state.value.copy(playback = song.copy(title = song.title.repeat(12), artist = song.artist.repeat(12)))
        showPlayer()
        for (name in listOf("Previous track", "Pause", "Next track")) {
            val node = compose.onNodeWithContentDescription(name)
            node.assertIsDisplayed().assertHeightIsAtLeast(48.dp)
            assertEquals(node.getUnclippedBoundsInRoot(), node.getBoundsInRoot())
        }
        capture("640x360-font150")
    }
}
