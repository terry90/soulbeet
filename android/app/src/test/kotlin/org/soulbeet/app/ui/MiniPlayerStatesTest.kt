package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Insets
import android.graphics.Rect
import android.view.DisplayCutout
import android.view.View
import android.view.WindowInsets
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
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
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import coil.imageLoader
import coil.memory.MemoryCache
import kotlinx.coroutines.flow.MutableStateFlow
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
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DeviceMove
import org.soulbeet.app.MoveEnd
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecisions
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
import java.time.Duration
import kotlin.math.roundToInt
import org.robolectric.shadows.ShadowSystemClock

internal fun cachePlayerTestArtwork() {
    val context = RuntimeEnvironment.getApplication()
    val sleeve = checkNotNull(AutoArtworkRenderer.renderOrGetCachedSleeve(context, "drive"))
    val key = MemoryCache.Key(CoverArtContentProvider.uriFor("test.art", "drive").toString())
    checkNotNull(context.imageLoader.memoryCache)[key] = MemoryCache.Value(BitmapFactory.decodeFile(sleeve.path))
}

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
    private val move = mutableStateOf<DeviceMove?>(null)
    private val width = mutableStateOf(390.dp)
    private val height = mutableStateOf(Dp.Infinity)
    private val position = MutableStateFlow(45_000L)
    private val taps = mutableListOf<String>()
    private val decidedAbout = mutableListOf<Set<String>>()
    private lateinit var view: View
    private lateinit var input: InputModeManager

    private fun showPanel(fontScale: Float = 1f) {
        RuntimeEnvironment.setFontScale(fontScale)
        cachePlayerTestArtwork()
        var tinted = false
        val decisions = SongDecisions { song, decision ->
            taps += decision.name
            decidedAbout += song.ids
        }
        compose.setContent {
            view = LocalView.current
            input = LocalInputModeManager.current
            val app = state.value
            val pb = app.effectivePlayback
            SoulbeetTheme(oledMode = app.config.oledMode) {
                Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas), contentAlignment = Alignment.BottomCenter) {
                    Box(Modifier.width(width.value).heightIn(max = height.value)) {
                        val showPlayer = pb.currentTrackId != null || app.isRemoteControlling
                        StudioBottomPanel(AppTab.LIBRARY, { taps += it.name }, "test.art", pb.coverArtId, showPlayer) { tint ->
                            CompositionLocalProvider(LocalSongDecisions provides decisions) { MiniPlayer(
                                app, position, "test.art", onExpand = { taps += "expand" }, onOpenConnect = { taps += "devices" },
                                onTogglePlayPause = { taps += "toggle" }, onRecover = { taps += it.name }, onSeekTo = { position.value = it },
                                onSkipNext = { taps += "next" }, onSkipPrevious = {},
                                onArtworkTint = { tint(it); tinted = true },
                                move = move.value,
                            ) }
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

    private fun render(name: String, app: AppUiState, control: String, widthDp: Int = 390) =
        render(name, app, compose.onNodeWithContentDescription(control), widthDp)

    private fun render(name: String, app: AppUiState, control: SemanticsNodeInteraction, widthDp: Int = 390) {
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
        control.assertIsDisplayed()
        capture(name)
    }

    @Test
    fun localPlayback() {
        showPanel()
        fun track(name: String, playback: MediaPlaybackUiState, control: String = "Pause") {
            render("local-$name", local.copy(playback = playback), control)
        }
        track("playing", song)
        track("google-cast", song.copy(castAvailable = true, castName = "Downstairs"))
        compose.onNodeWithText("Playing on Downstairs").assertIsDisplayed()
        track("paused", paused, "Play")
        press("play", "Play")
        track("buffering", song.copy(isPlaying = false, isBuffering = true, bufferedPositionMs = 45_000L))
        track("seek-pending", song.copy(isPlaying = false, isSeekPending = true, bufferedPositionMs = 0L))
        track("unknown-duration", song.copy(durationMs = 0L, bufferedPositionMs = 0L))
        track("favorite", song.copy(isStarred = true), "Favorited")
        track("rated", song.copy(userRating = 5))
        track("discovery", song.copy(isPendingDiscovery = true), "Keep")
        press("keep", "Keep")
        press("drop", "Drop")
        val cached = song.copy(isOfflineCached = true, bufferedPositionMs = song.durationMs)
        track("cached", cached)
        render("local-offline", local.copy(config = local.config.copy(offlineOnly = true), playback = cached), "Pause")
        compose.onNodeWithContentDescription("Devices").assertDoesNotExist()
        track("no-artwork", song.copy(coverArtId = null))
        track("missing-title", song.copy(coverArtId = null, title = "", artist = ""))
        compose.onNodeWithText("Untitled track").assertIsDisplayed()
        compose.onNodeWithText("Unknown artist").assertIsDisplayed()
        compose.runOnIdle { state.value = AppUiState(isBooting = false) }
        compose.onNodeWithTag("MiniPlayerCard", useUnmergedTree = true).assertDoesNotExist()
        capture("local-no-song")
    }

    /** Drop and Keep of a Discovery song stand where an own song has Next and its heart. */
    private fun word(id: Int): String = RuntimeEnvironment.getApplication().getString(id)

    private fun assertPlacesHold(name: String, first: AppUiState, widthDp: Int, least: Dp = 80.dp) {
        fun show(app: AppUiState) = compose.runOnIdle { state.value = app; width.value = widthDp.dp }.also { compose.waitForIdle() }
        fun box(id: Int) = compose.onNodeWithContentDescription(word(id)).getUnclippedBoundsInRoot()
        fun words() = compose.onNodeWithText(checkNotNull(first.playback.title), useUnmergedTree = true).getUnclippedBoundsInRoot()
            .also { assertTrue("$name: the name has ${it.right - it.left}", it.right - it.left >= least) }.right
        fun playing(discovery: Boolean) = first.copy(playback = first.playback.copy(isPendingDiscovery = discovery))
        show(playing(discovery = true))
        val (drop, keep, pause) = listOf(box(R.string.player_drop), box(R.string.player_keep), box(R.string.android_player_pause_cd))
        assertTrue("$name: no word reaches under Drop", words() <= drop.left)
        show(playing(discovery = false))
        assertEquals("$name: the heart has the place of Keep", keep, box(R.string.player_favorite_short))
        assertEquals("$name: Next has the place of Drop", drop, box(R.string.android_player_next_cd))
        assertEquals("$name: Play stays", pause, box(R.string.android_player_pause_cd))
        assertTrue("$name: nothing of the title stands where Drop comes", words() <= drop.left)
    }

    @Test
    fun theTwoPlacesAreHeldForEverySongAndForNone() {
        val long = song.copy(title = "The Lights Across the Water All Night Long")
        showPanel()
        for (widthDp in listOf(390, 360, 359, 320)) {
            val online = local.copy(playback = local.playback.copy(title = long.title))
            assertPlacesHold("online at $widthDp", online, widthDp)
            assertPlacesHold("offline only at $widthDp", online.copy(config = online.config.copy(offlineOnly = true)), widthDp)
        }
        // A device under control that plays nothing, and then its first song.
        compose.runOnIdle { taps.clear(); width.value = 390.dp; state.value = remote(FfiDevicePlatform.DESKTOP, "Studio PC", MediaPlaybackUiState()) }
        compose.waitForIdle()
        fun devices() = compose.onNodeWithContentDescription("Devices").getUnclippedBoundsInRoot()
        val devices = devices()
        for (words in listOf("Nothing playing", "Pick a track")) {
            val laid = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(words, useUnmergedTree = true).performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(laid) }
            assertFalse("$words is cut", laid.single().isLineEllipsized(0))
        }
        compose.runOnIdle { state.value = remote(FfiDevicePlatform.DESKTOP, "Studio PC", long.copy(isPendingDiscovery = true)) }
        compose.waitForIdle()
        assertEquals("the button for devices stays", devices.left, devices().left)
        compose.onNodeWithContentDescription("Drop").performTouchInput { click(center) }
        compose.runOnIdle { assertEquals("no press counts at once", emptyList<String>(), taps) }
        ShadowSystemClock.advanceBy(Duration.ofMillis(700))
        compose.onNodeWithContentDescription("Drop").performTouchInput { click(center) }
        compose.runOnIdle { assertEquals(listOf("DROP"), taps) }
    }

    /** A phone on its side gives the player the width the tabs leave: 275 dp. */
    private fun assertHeldOnItsSide(widthDp: Int) {
        width.value = widthDp.dp
        showPanel()
        val card = compose.onNodeWithTag("MiniPlayerCard", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue("beside the tabs: $card", card.right - card.left <= 276.dp)
        val long = local.copy(playback = song.copy(title = "The Lights Across the Water All Night Long"))
        assertPlacesHold("on its side at $widthDp", long, widthDp, least = 75.dp)
        capture("side-$widthDp-own")
        compose.runOnIdle { taps.clear(); state.value = long.copy(playback = long.playback.copy(isPendingDiscovery = true)) }
        compose.waitForIdle()
        capture("side-$widthDp-waiting")
        val drop = compose.onNodeWithContentDescription("Drop").getUnclippedBoundsInRoot()
        for (at in listOf("Drop", "Keep")) {
            val box = compose.onNodeWithContentDescription(at).getUnclippedBoundsInRoot()
            assertEquals("$at can be touched", 48f, (box.right - box.left).value, 0.6f)
        }
        compose.runOnIdle { state.value = local }
        compose.waitForIdle()
        assertTrue(compose.onNodeWithText("Night Drive", useUnmergedTree = true).getUnclippedBoundsInRoot().right <= drop.left)
        assertEquals("Next has the place of Drop", drop, compose.onNodeWithContentDescription("Next track").getUnclippedBoundsInRoot())
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w568dp-h320dp-land-xhdpi")
    fun theTwoPlacesAreHeldOnASmallPhoneOnItsSide() = assertHeldOnItsSide(568)

    @Test
    @Config(sdk = [34], qualifiers = "de-w390dp-h844dp-xhdpi")
    fun theNameHasRoomOnNarrowPhonesInGerman() = assertNarrowPhones("de")

    @Test
    @Config(sdk = [34], qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun theNameHasRoomOnNarrowPhonesInRussian() = assertNarrowPhones("ru")

    private fun assertNarrowPhones(language: String) {
        showPanel()
        val connect = word(R.string.player_devices_title)
        for (widthDp in listOf(320, 360)) {
            assertPlacesHold("$language at $widthDp", local, widthDp)
            compose.onAllNodesWithContentDescription(connect).assertCountEquals(if (widthDp < 360) 0 else 1)
            capture("$language-$widthDp-own")
            compose.runOnIdle { state.value = local.copy(playback = song.copy(isPendingDiscovery = true)) }
            capture("$language-$widthDp-waiting")
            compose.runOnIdle { state.value = remote(FfiDevicePlatform.DESKTOP, "Studio PC", MediaPlaybackUiState()) }
            compose.waitForIdle()
            capture("$language-$widthDp-idle")
            for (id in listOf(R.string.android_player_nothing_playing, R.string.android_player_pick_track)) {
                val laid = mutableListOf<TextLayoutResult>()
                compose.onNodeWithText(word(id), useUnmergedTree = true).performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(laid) }
                assertFalse("${word(id)} is cut at $widthDp", laid.single().isLineEllipsized(0))
            }
        }
    }

    @Test
    fun theSignOfPlayEndsAsFarInsideAsTheCoverBegins() {
        showPanel()
        val card = compose.onNodeWithTag("MiniPlayerCard", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val cover = compose.onNodeWithTag("MiniPlayerArtwork", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val button = compose.onNodeWithContentDescription("Pause").fetchSemanticsNode().boundsInRoot
        assertTrue("the whole target can be touched: $button", button.width >= with(compose.density) { 40.dp.toPx() })
        val picture = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        compose.runOnIdle { view.draw(Canvas(picture)) }
        val row = button.center.y.roundToInt()
        fun green(x: Int) = picture.getPixel(x, row).let { android.graphics.Color.green(it) > 220 && android.graphics.Color.red(it) < 140 }
        val ink = (view.width - 1 downTo view.width / 2).first(::green) + 1
        val inside = with(compose.density) { (card.right - ink).toDp() }
        val begins = with(compose.density) { (cover.left - card.left).toDp() }
        assertEquals("the cover begins", 10f, begins.value, 0.6f)
        assertEquals("the sign ends", 10f, inside.value, 1f)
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
    @OptIn(ExperimentalTestApi::class, ExperimentalComposeUiApi::class)
    fun otherPlayers() {
        showPanel()
        val desk = remote(FfiDevicePlatform.DESKTOP, "Studio PC", song)
        render("local-devices-available", desk.copy(controlledDeviceId = null), "Devices")
        render("remote-desktop-playing", desk, "Pause")
        compose.onNodeWithContentDescription("Devices").assertIsDisplayed()
        val device = compose.onNodeWithText("Playing on Studio PC").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performMouseInput { enter(device.center) }
        capture("hover-remote")
        compose.onRoot().performMouseInput { exit(Offset(-1f, -1f)) }
        press("remote", compose.onNodeWithText("Playing on Studio PC"))
        render("remote-desktop-paused", remote(FfiDevicePlatform.DESKTOP, "Studio PC", paused), "Play")
        compose.onNodeWithText("Paused on Studio PC").assertIsDisplayed()
        render("remote-missing-artist", remote(FfiDevicePlatform.DESKTOP, "Studio PC", song.copy(artist = "")), "Pause")
        compose.onNodeWithText("Unknown artist").assertIsDisplayed()
        compose.onNodeWithText("Pick a track").assertDoesNotExist()
        render("remote-web-paused", remote(FfiDevicePlatform.WEB, "Kitchen", paused), "Play")
        render("remote-car-compact", remote(FfiDevicePlatform.ANDROID_AUTO, "Family car", song), "Pause", 320)
        compose.onNodeWithContentDescription("Devices").assertDoesNotExist()
        render("remote-long-name", remote(FfiDevicePlatform.DESKTOP, "Recording studio in the upstairs bedroom", paused), "Play", 320)
        render("remote-desktop-idle", remote(FfiDevicePlatform.DESKTOP, "Studio PC", MediaPlaybackUiState()), "Play")
        compose.onNodeWithText("Pick a track").assertIsDisplayed()
        compose.onNodeWithTag("MiniPlayerRail", useUnmergedTree = true).assertDoesNotExist()
        render("remote-phone-idle", remote(FfiDevicePlatform.ANDROID, "Phone", MediaPlaybackUiState()), "Play")
        compose.runOnIdle { input.requestInputMode(InputMode.Keyboard) }
        compose.onNodeWithText("Nothing playing on Phone")
            .performSemanticsAction(SemanticsActions.RequestFocus).assertIsFocused()
        capture("focus-remote")
    }

    @Test
    @OptIn(ExperimentalComposeUiApi::class)
    fun theFocusGoesToTheButtonOfDevicesWhenTheMusicCameHome() {
        showPanel()
        state.value = remote(FfiDevicePlatform.DESKTOP, "Studio PC", song)
        compose.waitForIdle()
        compose.runOnIdle { input.requestInputMode(InputMode.Keyboard) }
        val strip = compose.onNodeWithText("Playing on Studio PC")
        strip.performSemanticsAction(SemanticsActions.RequestFocus).performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle { assertEquals(listOf("devices"), taps) }
        state.value = state.value.copy(showConnectSheet = true)
        compose.waitForIdle()
        state.value = local.copy(showConnectSheet = true)
        compose.waitForIdle()
        strip.assertDoesNotExist()
        state.value = local
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Devices").assertIsFocused()
    }

    @Test
    fun thePlayerButtonsStillWorkAfterALayoutWithNoHeight() {
        state.value = local.copy(playback = paused.copy(isPendingDiscovery = true))
        showPanel(1.5f)
        compose.runOnIdle { width.value = 0.dp; height.value = 0.dp }
        compose.waitForIdle()
        compose.runOnIdle { width.value = 320.dp; height.value = 488.dp }
        for (button in listOf("Drop", "Keep", "Play")) {
            compose.onNodeWithContentDescription(button).assertIsDisplayed().performTouchInput { click(center) }
        }
        compose.runOnIdle { assertEquals(listOf("DROP", "KEEP", "toggle"), taps) }
    }

    @Test
    fun largeType() {
        showPanel(1.5f)
        val longSong = song.copy(title = "The Lights Across the Water", artist = "Avery Lane and the Night Owls")
        render("layout-large-type", local.copy(playback = longSong), "Pause")
        render("layout-narrow-oled", local.copy(playback = longSong, config = local.config.copy(oledMode = true)), "Pause", 320)
        render("layout-remote-large-type", remote(FfiDevicePlatform.DESKTOP, "Studio PC", song), "Pause", 320)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w560dp-h320dp-land-xhdpi")
    fun landscapeWithSideCutoutAndLargeText() {
        width.value = 560.dp
        showPanel(1.5f)
        compose.runOnIdle {
            val side = with(compose.density) { 48.dp.roundToPx() }
            val cutout = DisplayCutout.Builder()
                .setSafeInsets(Insets.of(side, 0, 0, 0))
                .setBoundingRectLeft(Rect(0, 284, side, 356))
                .build()
            val insets = WindowInsets.Builder().setDisplayCutout(cutout)
                .setInsets(WindowInsets.Type.displayCutout(), Insets.of(side, 0, 0, 0)).build()
            view.rootView.findViewById<View>(android.R.id.content).dispatchApplyWindowInsets(insets)
        }
        fun assertFits(text: String) {
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(text, useUnmergedTree = true).assertIsDisplayed()
                .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            assertFalse(text, layouts.single().isLineEllipsized(0))
        }
        render("layout-landscape-playing", remote(FfiDevicePlatform.DESKTOP, "Studio PC", song), "Pause", 560)
        val card = compose.onNodeWithTag("MiniPlayerCard", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertTrue("Cutout must be applied: $card", card.left >= with(compose.density) { 48.dp.toPx() })
        // The two places beside it are held, so of a larger text the name shows what 75 dp can hold.
        val name = compose.onNodeWithText(song.title, useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("the name: $name", name.right - name.left >= 70.dp)
        assertFits("Discover")
        compose.onNodeWithContentDescription("Favorite").performTouchInput { click(center) }
        compose.onNodeWithContentDescription("Pause").performTouchInput { click(center) }
        render("layout-landscape-idle", remote(FfiDevicePlatform.DESKTOP, "Studio PC", MediaPlaybackUiState()), "Play", 560)
        assertFits("Nothing playing")
        assertFits("Pick a track")
        compose.onNodeWithText("Nothing playing on Studio PC").performTouchInput { click(center) }
        compose.onNodeWithContentDescription("Play").performTouchInput { click(center) }
        compose.onNodeWithText("Library").performTouchInput { click(center) }
        compose.runOnIdle { assertEquals(listOf("FAVORITE", "toggle", "devices", "toggle", "LIBRARY"), taps) }
    }

    @Test
    fun theButtonsAreAboutTheSongOfTheOtherDeviceAndWaitWithIt() {
        val waiting = song.copy(currentTrackId = "there", isPendingDiscovery = true)
        val there = remote(FfiDevicePlatform.ANDROID, "Living room", waiting)
        val names = listOf("Drop", "Keep")
        fun places() = names.map { compose.onNodeWithContentDescription(it).getUnclippedBoundsInRoot() }
        fun decide() {
            // Drop and Keep came where Next and the heart were, and there no press counts at once.
            ShadowSystemClock.advanceBy(Duration.ofMillis(1_600))
            names.forEach { compose.onNodeWithContentDescription(it).performTouchInput { click(center) } }
        }
        showPanel()
        render("remote-decide", there, compose.onNodeWithText("Playing on Living room"))
        val before = places()
        decide()
        compose.runOnIdle {
            assertEquals(listOf("DROP", "KEEP"), taps)
            assertEquals(listOf(setOf("there"), setOf("there")), decidedAbout)
        }

        val gone = there.copy(
            connectState = FfiConnectState(false, emptyList(), null, emptyMap()),
            awayDevice = there.controlledDevice,
        )
        val spoken = SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)
        fun line(says: String) = compose.onNodeWithText(says)
        render("remote-away", gone, line("Reconnecting to Living room…"))
        assertEquals("nothing moves", before, places())
        line("Reconnecting to Living room…").assert(spoken)
        for (name in names + "Pause") compose.onNodeWithContentDescription(name).assertIsNotEnabled()
        decide()
        compose.onNodeWithContentDescription("Pause").performTouchInput { click(center) }
        compose.runOnIdle { assertEquals("each press is answered", listOf("DROP", "KEEP", "DROP", "KEEP", "toggle"), taps) }
        compose.runOnIdle { state.value = gone.copy(showNowPlayingSheet = true) }
        line("Reconnecting to Living room…").assert(!spoken)
        render("remote-dropped", there.copy(droppedThere = "there"), line("Playing on Living room"))
        assertEquals("nothing moves", before, places())
        decide()
        compose.runOnIdle { assertEquals("a song that leaves takes no press", 5, taps.size) }
        render("remote-away-narrow", gone, line("Reconnecting to Living room…"), 320)
    }

    /** The device can be read in every state, with its number. */
    private fun checkTheNameCanBeRead(case: String, name: String, begins: String) {
        width.value = 320.dp
        showPanel(2f)
        val there = remote(FfiDevicePlatform.WEB, name, song)
        val waits = there.copy(controlledDeviceId = null, playback = paused)
        val moving = DeviceMove("m1", null, MoveEnd("remote", name), "song", song.title, true, 45_000uL, 0uL)
        val states = listOf(
            Triple("playing", there, null),
            Triple("paused", remote(FfiDevicePlatform.WEB, name, paused), null),
            Triple("nothing", remote(FfiDevicePlatform.WEB, name, MediaPlaybackUiState()), null),
            Triple("away", there.copy(connectState = FfiConnectState(false, emptyList(), null, emptyMap()), awayDevice = there.controlledDevice), null),
            Triple("moving", waits, moving),
            Triple("no-answer", waits, moving.copy(isMoving = false)),
        )
        for ((said, shown, moves) in states) {
            state.value = shown
            move.value = moves
            compose.waitForIdle()
            capture("strip-$case-$said")
            val line = compose.onNode(hasAnyAncestor(hasTestTag("MusicStrip")) and hasText("", substring = true), useUnmergedTree = true)
            val drawn = mutableListOf<TextLayoutResult>()
            line.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(drawn) }
            val text = drawn.single().layoutInput.text.text
            assertTrue("$said: $text", begins in text && (" (" !in name || "(2)" in text))
            assertFalse("$said: $text", drawn.single().hasVisualOverflow)
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theNameCanBeReadOnANarrowPhoneWithLargeText() = checkTheNameCanBeRead("large-en", "Kitchen", "Kitchen")

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h460dp-xhdpi")
    fun theNumberOfALongNameCanBeReadToo() = checkTheNameCanBeRead("large-long", "Samsung Internet on Android (2)", "Sams")

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theNameCanBeReadInGerman() = checkTheNameCanBeRead("large-de", "Kitchen", "Kitchen")

    @Test
    fun theStripStaysInItsPlaceWhateverItSays() {
        showPanel()
        val there = remote(FfiDevicePlatform.ANDROID, "Recording studio in the upstairs bedroom", song)
        val playing = "Playing on Recording studio in the…"
        fun places() = listOf("MusicStrip", "MiniPlayerCard")
            .map { compose.onNodeWithTag(it, useUnmergedTree = true).getUnclippedBoundsInRoot() }
        for (widthDp in listOf(390, 320)) {
            render("strip-playing-$widthDp", there, compose.onNodeWithText(playing), widthDp)
            val before = places()
            val waits = there.copy(controlledDeviceId = null, playback = paused)
            move.value = DeviceMove(
                "m1", null, MoveEnd("remote", "Recording studio in the upstairs bedroom"), "song", song.title, true, 45_000uL, 0uL,
            )
            render("strip-moving-$widthDp", waits, compose.onNodeWithText("Moving to Recording studio in the…"), widthDp)
            assertEquals("moving at $widthDp", before, places())
            move.value = move.value?.copy(isMoving = false)
            render("strip-no-answer-$widthDp", waits, compose.onNodeWithText("did not answer. Paused here.", substring = true), widthDp)
            assertEquals("no answer at $widthDp", before, places())
            move.value = null
        }
    }

    private fun press(name: String, description: String) = press(name, compose.onNodeWithContentDescription(description))

    private fun press(name: String, action: SemanticsNodeInteraction) {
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
        val preview = compose.onNodeWithText("01:30 / 03:00").fetchSemanticsNode()
        val panel = compose.onNodeWithTag("StudioBottomPanel", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val bubbleBottom = preview.positionInRoot.y + preview.size.height + with(compose.density) { 7.dp.toPx() }
        assertTrue("Seek preview must clear the panel", bubbleBottom + with(compose.density) { 6.dp.toPx() } <= panel.top)
        capture("touch-seek-preview", top = 48)
        rail.performTouchInput { up() }
        compose.runOnIdle { assertEquals(90_000L, position.value) }
        capture("touch-seek-release")
        root.performMouseInput { enter(title) }
        capture("hover-song")
        root.performMouseInput { exit(Offset(-1f, -1f)) }
        for ((name, description) in listOf("devices" to "Devices", "favorite" to "Favorite", "pause" to "Pause")) {
            val point = compose.onNodeWithContentDescription(description).fetchSemanticsNode().boundsInRoot.center
            root.performMouseInput { enter(point) }
            capture("hover-$name")
            // The name of the button may stand in a window of its own now.
            compose.onAllNodes(isRoot()).onFirst().performMouseInput { exit(Offset(-1f, -1f)) }
            press(name, description)
        }
        compose.runOnIdle { input.requestInputMode(InputMode.Keyboard) }
        pause.performSemanticsAction(SemanticsActions.RequestFocus).assertIsFocused()
        capture("focus-pause")
        compose.onNodeWithText(song.title).performSemanticsAction(SemanticsActions.RequestFocus).assertIsFocused()
        capture("focus-song")
    }
}
