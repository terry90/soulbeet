package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import coil.imageLoader
import coil.memory.MemoryCache
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.AutoArtworkRenderer
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.MediaPlaybackUiState
import java.io.File
import kotlin.math.roundToInt

/** SOULBEET_SCREENSHOT_DIR saves the real panel and its interaction states at 2x. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class MiniPlayerStatesTest {
    @get:Rule val compose = createComposeRule()

    private val song = MediaPlaybackUiState(
        currentTrackId = "song", title = "Night Drive", artist = "Avery Lane", coverArtId = "drive",
        isPlaying = true, playWhenReady = true, durationMs = 180_000L, bufferedPositionMs = 109_000L,
    )
    private val paused = song.copy(isPlaying = false, playWhenReady = false)
    private val local = AppUiState(isBooting = false, playback = song)
    private val state = mutableStateOf(local)
    private val width = mutableStateOf(390.dp)
    private val position = MutableStateFlow(45_000L)
    private lateinit var view: View
    private lateinit var input: InputModeManager

    private fun showPanel(fontScale: Float = 1f) {
        RuntimeEnvironment.setFontScale(fontScale)
        val context = RuntimeEnvironment.getApplication()
        val sleeve = checkNotNull(AutoArtworkRenderer.renderOrGetCachedSleeve(context, "drive"))
        val key = MemoryCache.Key(CoverArtContentProvider.uriFor("test.art", "drive").toString())
        checkNotNull(context.imageLoader.memoryCache)[key] = MemoryCache.Value(BitmapFactory.decodeFile(sleeve.path))
        var tinted = false
        compose.setContent {
            view = LocalView.current
            input = LocalInputModeManager.current
            val app = state.value
            val pb = app.effectivePlayback
            SoulbeetTheme(oledMode = app.config.oledMode) {
                Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas), contentAlignment = Alignment.BottomCenter) {
                    Box(Modifier.width(width.value)) {
                        val showPlayer = pb.currentTrackId != null || app.isRemoteControlling
                        StudioBottomPanel(AppTab.LIBRARY, {}, "test.art", pb.coverArtId, showPlayer) { tint ->
                            MiniPlayer(
                                app, position, "test.art", onExpand = {}, onOpenConnect = {}, onTogglePlayPause = {},
                                onSeekTo = { position.value = it }, onSkipNext = {}, onSkipPrevious = {}, onContextAction = {},
                                onArtworkTint = { tint(it); tinted = true },
                            )
                        }
                    }
                }
            }
        }
        compose.waitUntil(5_000) { tinted }
    }

    private fun capture(name: String, top: Int = 12) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        compose.waitForIdle()
        val bounds = compose.onNodeWithTag("StudioBottomPanel", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val margin = with(compose.density) { top.dp.roundToPx() }
        val bitmap = Bitmap.createBitmap(bounds.width.roundToInt(), bounds.height.roundToInt() + margin, Bitmap.Config.ARGB_8888)
        compose.runOnIdle {
            view.draw(Canvas(bitmap).apply { translate(-bounds.left, margin - bounds.top) })
        }
        File(dir).mkdirs()
        File(dir, "mini-$name.png").outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) }
    }

    private fun render(name: String, app: AppUiState, control: String, widthDp: Int = 390) {
        // The automatic test clock suppresses the infinite buffering sweep.
        val buffering = app.playback.isBuffering
        if (buffering) compose.mainClock.autoAdvance = false
        compose.runOnIdle {
            state.value = app
            width.value = widthDp.dp
        }
        if (buffering) {
            compose.waitForIdle()
            compose.mainClock.advanceTimeBy(704)
            compose.mainClock.autoAdvance = true
        }
        compose.onNodeWithContentDescription(control).assertIsDisplayed()
        capture(name)
    }

    @Test
    fun localPlayback() {
        showPanel()
        fun track(name: String, playback: MediaPlaybackUiState, control: String = "Pause") {
            render("local-$name", local.copy(playback = playback), control)
        }
        track("playing", song)
        track("paused", paused, "Play")
        press("play", "Play")
        track("buffering", song.copy(isPlaying = false, isBuffering = true, bufferedPositionMs = 45_000L))
        track("seek-pending", song.copy(isPlaying = false, isSeekPending = true, bufferedPositionMs = 0L))
        track("unknown-duration", song.copy(durationMs = 0L, bufferedPositionMs = 0L))
        track("favorite", song.copy(isStarred = true), "Remove from favorites")
        track("rated", song.copy(userRating = 5))
        track("discovery", song.copy(isPendingDiscovery = true), "Keep discovery track")
        press("keep", "Keep discovery track")
        track("no-artwork", song.copy(coverArtId = null))
        track("missing-title", song.copy(coverArtId = null, title = "", artist = ""))
        val cached = song.copy(isOfflineCached = true, bufferedPositionMs = song.durationMs)
        track("cached", cached)
        render("local-offline", local.copy(config = local.config.copy(offlineOnly = true), playback = cached), "Pause")
        compose.onNodeWithContentDescription("Connect devices").assertDoesNotExist()
        compose.runOnIdle { state.value = AppUiState(isBooting = false) }
        compose.onNodeWithTag("MiniPlayerCard", useUnmergedTree = true).assertDoesNotExist()
        capture("local-no-song")
    }

    private fun remote(platform: FfiDevicePlatform, name: String, playback: MediaPlaybackUiState): AppUiState {
        val snapshot = buildPlaybackSnapshotFromState(playback, position.value, emptyList(), 0.7f, false, false, FfiConnectRepeatMode.OFF)
        val device = FfiConnectDevice("remote", name, platform, true, 100L, snapshot)
        return local.copy(
            connectState = FfiConnectState(true, listOf(device), device.deviceId, mapOf(device.deviceId to snapshot)),
            controlledDeviceId = device.deviceId,
        )
    }

    @Test
    @OptIn(ExperimentalTestApi::class)
    fun otherPlayers() {
        showPanel()
        val desk = remote(FfiDevicePlatform.DESKTOP, "Studio PC", song)
        render("local-devices-available", desk.copy(controlledDeviceId = null), "Connect devices")
        render("remote-desktop-playing", desk, "Pause")
        compose.onNodeWithContentDescription("Connect devices").assertIsDisplayed()
        val device = compose.onNodeWithContentDescription("Listening on Studio PC").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performMouseInput { enter(device.center) }
        capture("hover-remote")
        compose.onRoot().performMouseInput { exit(Offset(-1f, -1f)) }
        press("remote", "Listening on Studio PC")
        render("remote-desktop-paused", remote(FfiDevicePlatform.DESKTOP, "Studio PC", paused), "Play")
        compose.onNodeWithContentDescription("Controlling Studio PC").assertIsDisplayed()
        render("remote-desktop-idle", remote(FfiDevicePlatform.DESKTOP, "Studio PC", MediaPlaybackUiState()), "Play")
        compose.onNodeWithText("Pick a track to begin").assertIsDisplayed()
        render("remote-web-paused", remote(FfiDevicePlatform.WEB, "Kitchen", paused), "Play")
        render("remote-phone-idle", remote(FfiDevicePlatform.ANDROID, "Phone", MediaPlaybackUiState()), "Play")
        render("remote-car-compact", remote(FfiDevicePlatform.ANDROID_AUTO, "Family car", song), "Pause", 320)
        compose.onNodeWithContentDescription("Connect devices").assertDoesNotExist()
        render("remote-long-name", remote(FfiDevicePlatform.DESKTOP, "Recording studio in the upstairs bedroom", paused), "Play", 320)
    }

    @Test
    fun largeType() {
        showPanel(1.5f)
        val longSong = song.copy(title = "The Lights Across the Water", artist = "Avery Lane and the Night Owls")
        render("layout-large-type", local.copy(playback = longSong), "Pause")
        render("layout-narrow-oled", local.copy(playback = longSong, config = local.config.copy(oledMode = true)), "Pause", 320)
        render("layout-remote-large-type", remote(FfiDevicePlatform.DESKTOP, "Studio PC", song), "Pause", 320)
    }

    private fun press(name: String, description: String) {
        val action = compose.onNodeWithContentDescription(description)
        action.performTouchInput { down(center) }
        capture("press-$name")
        action.performTouchInput { cancel() }
    }

    @Test
    @OptIn(ExperimentalTestApi::class, ExperimentalComposeUiApi::class)
    fun interactionFeedback() {
        showPanel()
        val root = compose.onRoot()
        val title = compose.onNodeWithText(song.title, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot.center
        val pause = compose.onNodeWithContentDescription("Pause")
        val end = pause.fetchSemanticsNode().boundsInRoot.center
        root.performTouchInput { down(title) }
        capture("touch-hold")
        root.performTouchInput { moveTo(end) }
        capture("touch-swipe-right")
        root.performTouchInput { moveTo(title + Offset(10f, 20f)) }
        capture("touch-reverse")
        root.performTouchInput { cancel() }
        capture("touch-cancel")
        root.performTouchInput { down(end); moveTo(title) }
        capture("touch-swipe-left")
        root.performTouchInput { up() }
        capture("touch-release")
        val rail = compose.onNodeWithTag("MiniPlayerRail", useUnmergedTree = true)
        rail.performTouchInput { down(percentOffset(0.25f, 0.5f)); moveTo(center) }
        capture("touch-seek-preview", top = 40)
        rail.performTouchInput { up() }
        compose.runOnIdle { assertEquals(90_000L, position.value) }
        capture("touch-seek-release")
        root.performMouseInput { enter(title) }
        capture("hover-song")
        root.performMouseInput { exit(Offset(-1f, -1f)) }
        for ((name, description) in listOf("devices" to "Connect devices", "favorite" to "Favorite", "pause" to "Pause")) {
            val point = compose.onNodeWithContentDescription(description).fetchSemanticsNode().boundsInRoot.center
            root.performMouseInput { enter(point) }
            capture("hover-$name")
            root.performMouseInput { exit(Offset(-1f, -1f)) }
            press(name, description)
        }
        compose.runOnIdle { input.requestInputMode(InputMode.Keyboard) }
        pause.performSemanticsAction(SemanticsActions.RequestFocus).assertIsFocused()
        capture("focus-pause")
        compose.onNodeWithText(song.title).performSemanticsAction(SemanticsActions.RequestFocus).assertIsFocused()
        capture("focus-song")
    }
}
