package org.soulbeet.app.tv

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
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
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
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
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import java.io.File
import org.soulbeet.media.R as MediaR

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
                        onRecover = { actions += it.name },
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
    fun theTvStaysOnBetweenSongsAndMayTurnOffAfterAPause() {
        compose.setContent {
            view = LocalView.current
            KeepTvOn(state.value.playback.tvPlaybackActive)
        }
        fun staysOnWith(playback: MediaPlaybackUiState): Boolean {
            compose.runOnIdle { state.value = state.value.copy(playback = playback) }
            return compose.runOnIdle { view.keepScreenOn }
        }
        assertTrue(staysOnWith(song.copy(playWhenReady = true)))
        assertTrue(staysOnWith(song.copy(isPlaying = false, playWhenReady = true, isBuffering = true)))
        assertFalse(staysOnWith(song.copy(isPlaying = false, playWhenReady = false)))
        assertTrue(staysOnWith(song.copy(playWhenReady = true)))
        assertFalse(staysOnWith(MediaPlaybackUiState()))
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

    @Test
    fun nextKeepsTheFocusWhenItLeavesAFailedSong() {
        showPlayer()
        val focused = { compose.onNode(isFocused() and hasClickAction()) }
        for ((key, name) in listOf(Key.DirectionRight to "next", Key.DirectionLeft to "previous")) {
            compose.runOnIdle {
                actions.clear()
                state.value = state.value.copy(
                    playback = song.copy(notice = PlaybackNotice.Failed(PlaybackFailure.LOAD), isPlaying = false),
                )
            }
            compose.waitForIdle()
            compose.onNode(hasContentDescription("Retry Paper Lanterns") and hasClickAction()).assertIsFocused()
                .performKeyInput { pressKey(key) }
            focused().performKeyInput { pressKey(Key.DirectionCenter) }
            compose.runOnIdle {
                state.value = state.value.copy(playback = song.copy(currentTrackId = "b", title = "Quiet Antenna"))
            }
            compose.waitForIdle()
            focused().performKeyInput { pressKey(Key.DirectionCenter) }
            compose.runOnIdle { assertEquals(listOf(name, name), actions) }
        }
    }

    private fun checkWhereAMusicServerIsConnected() {
        showPlayer()
        compose.runOnIdle {
            state.value = state.value.copy(
                playback = song.copy(notice = PlaybackNotice.Failed(PlaybackFailure.NO_SERVER), isPlaying = false),
            )
        }
        val where = RuntimeEnvironment.getApplication().getString(MediaR.string.player_failed_no_server_tv)
        compose.onNodeWithText(where).assertIsDisplayed()
        compose.onNodeWithContentDescription("Paper Lanterns. $where").assertIsDisplayed()
    }

    @Test
    fun theTvAsksForTheServerWhereItCanBeConnected() = checkWhereAMusicServerIsConnected()

    @Test
    @Config(qualifiers = "de-w960dp-h540dp-land-xhdpi")
    fun theTvAsksForTheServerWhereItCanBeConnectedInGerman() = checkWhereAMusicServerIsConnected()

    @Test
    @Config(qualifiers = "es-w960dp-h540dp-land-xhdpi")
    fun theTvAsksForTheServerWhereItCanBeConnectedInSpanish() = checkWhereAMusicServerIsConnected()

    @Test
    @Config(qualifiers = "fr-w960dp-h540dp-land-xhdpi")
    fun theTvAsksForTheServerWhereItCanBeConnectedInFrench() = checkWhereAMusicServerIsConnected()

    @Test
    @Config(qualifiers = "ru-w960dp-h540dp-land-xhdpi")
    fun theTvAsksForTheServerWhereItCanBeConnectedInRussian() = checkWhereAMusicServerIsConnected()

    @Test
    fun aRemovedSongDimsTheWholeButtonAndKeepsTheRing() {
        showPlayer()
        fun colors(name: String): Pair<Int, Int> {
            compose.waitForIdle()
            val at = compose.onNode(hasContentDescription(name) and hasClickAction()).getBoundsInRoot()
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            compose.runOnUiThread { view.draw(Canvas(bitmap)) }
            fun pixel(xDp: Float, yDp: Float) =
                bitmap.getPixel((xDp * compose.density.density).toInt(), (yDp * compose.density.density).toInt())
            val middle = (at.left + at.right).value / 2
            // The ring stands around the circle that is pressed.
            return pixel(middle, at.top.value + 6f) to pixel(middle, at.top.value - 4f)
        }
        val playing = colors("Pause")
        compose.runOnIdle {
            state.value = state.value.copy(
                playback = song.copy(notice = PlaybackNotice.Failed(PlaybackFailure.MISSING), isPlaying = false),
            )
        }
        val removed = colors("Play")
        assertTrue("half the green", Color.green(removed.first) < Color.green(playing.first) * 3 / 4)
        assertEquals("the ring", playing.second, removed.second)
    }

    @Test
    fun aSongThatDoesNotLoadOffersRetryUnderOkAndMovesNothing() {
        showPlayer()
        fun button(name: String) = compose.onNode(hasContentDescription(name) and hasClickAction())
        fun places(control: String) = listOf("Previous track", control, "Next track")
            .map { button(it).getBoundsInRoot() } +
            listOf(song.title, "01:44").map { compose.onNodeWithText(it).getBoundsInRoot() }
        val before = places("Pause")
        val artist = compose.onNodeWithText(song.artist).getBoundsInRoot()
        fun play(notice: PlaybackNotice?) {
            compose.mainClock.autoAdvance = notice != PlaybackNotice.Retrying
            compose.runOnIdle {
                state.value = state.value.copy(playback = song.copy(notice = notice, isPlaying = notice == null))
            }
            compose.waitForIdle()
            compose.mainClock.advanceTimeBy(500)
        }

        play(PlaybackNotice.Trying)
        assertEquals(before, places("Pause"))
        capture("trying")
        button("Pause").performKeyInput { pressKey(Key.DirectionRight) }
        button("Next track").assertIsFocused()

        play(PlaybackNotice.Failed(PlaybackFailure.LOAD))
        assertEquals(before, places("Retry Paper Lanterns"))
        assertEquals(artist.top, compose.onNodeWithText("Couldn't load this song").getBoundsInRoot().top)
        capture("failed")
        val retry = button("Retry Paper Lanterns")
        retry.assertIsFocused().performKeyInput { pressKey(Key.DirectionCenter) }
        play(PlaybackNotice.Retrying)
        assertEquals(before, places("Pause"))
        button("Pause").assertIsFocused().performKeyInput { pressKey(Key.DirectionCenter) }
        capture("retrying")

        play(PlaybackNotice.Failed(PlaybackFailure.MISSING))
        capture("missing")
        button("Play").assertIsNotEnabled().assertIsFocused()
            .performKeyInput { pressKey(Key.DirectionCenter) }
        play(null)
        assertEquals(before, places("Pause"))
        button("Pause").assertIsFocused()
        compose.runOnIdle { assertEquals(listOf("RETRY"), actions) }
    }

    @Test
    fun everyReasonIsReadInThePlaceOfTheArtist() {
        showPlayer()
        val artist = compose.onNodeWithText(song.artist).getBoundsInRoot()
        for (cause in PlaybackFailure.entries) {
            val notice = PlaybackNotice.Failed(cause)
            compose.runOnIdle { state.value = state.value.copy(playback = song.copy(notice = notice, isPlaying = false)) }
            val words = RuntimeEnvironment.getApplication().getString(if (cause == PlaybackFailure.NO_SERVER) cause.detail else cause.label)
            assertEquals(words, artist.top, compose.onNodeWithText(words).getBoundsInRoot().top)
            capture(cause.name.lowercase().replace('_', '-'))
        }
    }
}
