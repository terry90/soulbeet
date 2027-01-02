package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Insets
import android.graphics.Rect
import android.view.DisplayCutout
import android.view.View
import android.view.WindowInsets
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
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
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.UiNotice
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.PlaybackSeekBar
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.MediaPlaybackUiState

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp")
class PlaybackSeekBarTest {
    @get:Rule val compose = createComposeRule()

    private val track = mutableStateOf("first")
    private val device = mutableStateOf<String?>(null)
    private val duration = mutableStateOf(180_000L)
    private val position = MutableStateFlow(45_000L)
    private val seeks = mutableListOf<Long>()
    private var sheetMoves = 0
    private val slider
        get() = compose.onNode(
            SemanticsMatcher.keyIsDefined(SemanticsProperties.ProgressBarRangeInfo),
            useUnmergedTree = true,
        )
    private val shownMs
        get() = slider.fetchSemanticsNode().config[SemanticsProperties.ProgressBarRangeInfo].current.toLong()

    private fun showPlayerBar(direction: LayoutDirection = LayoutDirection.Ltr) {
        compose.setContent {
            SoulbeetTheme {
                CompositionLocalProvider(LocalLayoutDirection provides direction) {
                    val sheet = rememberDraggableState { sheetMoves++ }
                    Box(Modifier.draggable(sheet, Orientation.Vertical)) {
                        PlaybackSeekBar(
                            trackId = track.value,
                            deviceId = device.value,
                            playbackPositionMs = position,
                            durationMs = duration.value,
                            onSeekTo = { seeks.add(it) },
                        )
                    }
                }
            }
        }
    }

    @Test
    fun mostlyVerticalDragDoesNotSeekDespiteSidewaysDrift() {
        showPlayerBar()
        slider.performTouchInput {
            swipe(center, center + Offset(10.dp.toPx(), 120.dp.toPx()))
        }
        assertEquals(position.value, shownMs)
        compose.runOnIdle { assertTrue(seeks.isEmpty()) }
    }

    @Test
    fun tappingTheLeftQuarterInRightToLeftLayoutSeeksThreeQuartersThroughTheSong() {
        showPlayerBar(LayoutDirection.Rtl)
        slider.performTouchInput { click(percentOffset(0.25f, 0.5f)) }
        compose.runOnIdle { assertTrue(seeks.single() in 130_000L..140_000L) }
    }

    @Test
    fun downwardDriftBeforeHorizontalDragKeepsTheSheetStillAndSeeksOnceOnRelease() {
        showPlayerBar()
        slider.performTouchInput {
            down(percentOffset(0.25f, 0.5f))
            moveBy(Offset(2.dp.toPx(), 12.dp.toPx()))
            moveTo(Offset(width * 0.75f, centerY + 12.dp.toPx()))
        }
        compose.runOnIdle {
            assertTrue(seeks.isEmpty())
            position.value = 46_000L
        }
        assertTrue(shownMs in 130_000L..140_000L)
        slider.performTouchInput { up() }
        compose.runOnIdle {
            assertEquals(0, sheetMoves)
            assertTrue(seeks.single() in 130_000L..140_000L)
        }
    }

    private lateinit var playerView: View

    private fun showMiniPlayer(width: Dp = 390.dp, name: String = "Test song", artist: String = ""): List<String> {
        val actions = mutableListOf<String>()
        val decisions = SongDecisions { song, decision -> actions.add("$decision ${song.trackId}") }
        compose.setContent {
            SoulbeetTheme {
                val playback = MediaPlaybackUiState(currentTrackId = track.value, title = name, artist = artist, durationMs = 180_000L)
                playerView = LocalView.current
                CompositionLocalProvider(LocalSongDecisions provides decisions) { MiniPlayer(
                    state = AppUiState(playback = playback),
                    playbackPositionMs = position,
                    artAuthority = "test",
                    onExpand = { actions.add("expand") },
                    onOpenConnect = { actions.add("connect") },
                    onTogglePlayPause = { actions.add("play") },
                    onRecover = {},
                    onSkipNext = { actions.add("next") },
                    onSkipPrevious = { actions.add("previous") },
                    onSeekTo = { seeks.add(it) },
                    modifier = Modifier.width(width).padding(top = 96.dp),
                ) }
            }
        }
        return actions
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun miniPlayerCentersTheRailAboveTheExtraDragSpace() {
        showMiniPlayer()
        fun bounds(tag: String) = compose.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val card = bounds("MiniPlayerCard")
        val art = bounds("MiniPlayerArtwork")
        val rail = bounds("MiniPlayerRail")
        val thumb = bounds("MiniPlayerThumb")
        with(compose.density) {
            assertEquals(rail.center.y, thumb.center.y, 1f)
            assertEquals(94.dp.toPx(), card.height, 1f)
            assertEquals(15.dp.toPx(), rail.center.y - art.bottom, 1f)
            assertEquals(29.dp.toPx(), card.bottom - rail.center.y, 1f)
            assertTrue(slider.fetchSemanticsNode().boundsInRoot.height >= 44.dp.roundToPx())
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun bottomPanelBlocksListTapsAndShrinksToSelectableTabsWhenPlaybackEnds() {
        val selected = mutableStateOf(AppTab.HOME)
        val showPlayer = mutableStateOf(true)
        var taps = 0
        var inset = 0.dp
        val playback = MediaPlaybackUiState(currentTrackId = "song", title = "Test song", durationMs = 180_000L)
        compose.setContent {
            SoulbeetTheme {
                StudioScaffold(
                    topBar = {},
                    bottomBar = {
                        StudioBottomPanel(
                            selectedTab = selected.value,
                            onSelectTab = { selected.value = it },
                            artAuthority = "test",
                            coverArtId = null,
                            showPlayer = showPlayer.value,
                        ) { onArtworkTint ->
                            MiniPlayer(
                                state = AppUiState(playback = playback),
                                playbackPositionMs = position,
                                artAuthority = "test",
                                onArtworkTint = onArtworkTint,
                                onExpand = {}, onOpenConnect = {}, onTogglePlayPause = {}, onRecover = {},
                                onSeekTo = { seeks.add(it) },
                                onSkipNext = {}, onSkipPrevious = {},
                            )
                        }
                    },
                ) { padding ->
                    inset = padding.calculateBottomPadding()
                    LazyColumn(Modifier.fillMaxSize().testTag("songs"), contentPadding = padding) {
                        item { Box(Modifier.fillMaxWidth().height(1_000.dp).clickable { taps++ }) }
                    }
                }
            }
        }
        fun bounds(tag: String) = compose.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val panel = bounds("StudioBottomPanel")
        val songs = bounds("songs")
        assertEquals(panel.bottom, songs.bottom, 1f)
        assertEquals(panel.height, with(compose.density) { inset.toPx() }, 1f)
        val rail = bounds("MiniPlayerRail")
        val divider = bounds("PlayerDivider")
        val icon = bounds("TabIcon-HOME")
        val art = bounds("MiniPlayerArtwork")
        assertEquals("the progress begins with the cover", art.left, rail.left, 1f)
        assertEquals("the line above the tabs too", art.left, divider.left, 1f)
        assertEquals(panel.right - divider.right, panel.right - rail.right, 1f)
        assertEquals(divider.center.y - rail.center.y, icon.top - divider.center.y, 1.5f)
        compose.onRoot().performTouchInput { click(divider.center + Offset(0f, 4.dp.toPx())) }
        compose.runOnIdle { assertTrue(seeks.isEmpty()) }
        compose.onRoot().performTouchInput { click(Offset(6.dp.toPx(), rail.center.y)) }
        compose.runOnIdle { assertEquals(0, taps) }
        compose.onRoot().performTouchInput { click(Offset(6.dp.toPx(), panel.top - 16.dp.toPx())) }
        compose.runOnIdle { assertEquals(1, taps) }

        compose.onRoot().performTouchInput { down(rail.center) }
        compose.runOnIdle { showPlayer.value = false }
        compose.onNodeWithTag("MiniPlayerCard", useUnmergedTree = true).assertDoesNotExist()
        compose.onRoot().performTouchInput { up() }
        val idle = bounds("StudioBottomPanel")
        with(compose.density) {
            assertEquals(99.dp.toPx(), panel.height - idle.height, 1f)
            assertEquals(idle.height, inset.toPx(), 1f)
        }
        compose.onNodeWithText("Home").assertIsSelected()
        val library = compose.onNodeWithText("Library")
        library.performTouchInput {
            down(center)
            cancel()
        }
        library.assertIsNotSelected().performTouchInput { click(center) }
        library.assertIsSelected()
        compose.onNodeWithText("Home").assertIsNotSelected()
        compose.runOnIdle {
            assertTrue(seeks.isEmpty())
            assertEquals(1, taps)
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "en-w560dp-h320dp-land-xhdpi")
    fun remotePlayerLeavesLibraryReachableBesideACutout() = checkRemoteLibrary(1f)

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "en-w560dp-h320dp-land-xhdpi")
    fun remotePlayerLeavesLibraryReachableWithLargeText() = checkRemoteLibrary(1.5f)

    private fun checkRemoteLibrary(fontScale: Float) {
        RuntimeEnvironment.setFontScale(fontScale)
        val playback = MediaPlaybackUiState(currentTrackId = "song", title = "Night Drive", artist = "Avery Lane", durationMs = duration.value)
        val snapshot = buildPlaybackSnapshotFromState(
            playback, position.value, emptyList(), 0.7f, false, false, FfiConnectRepeatMode.OFF,
        ).copy(coverArtId = "")
        val pc = FfiConnectDevice("pc", "Studio PC", FfiDevicePlatform.DESKTOP, true, 100L, snapshot)
        val state = AppUiState(
            connectState = FfiConnectState(true, listOf(pc), pc.deviceId, mapOf(pc.deviceId to snapshot)),
            controlledDeviceId = pc.deviceId,
        )
        val notice = mutableStateOf<UiNotice?>(null)
        var taps = 0
        compose.setContent {
            playerView = LocalView.current
            SoulbeetTheme {
                FloatingNotice(notice.value, onDismiss = { notice.value = null })
                StudioScaffold(
                    topBar = {
                        SoulbeetTopAppBar(
                            title = "Library", offline = OfflineShown.ONLINE, unreadNotifications = 0, activeTransfers = 0,
                            needsAttentionTransfers = 0, showConnectAction = true, isRemoteControlling = true,
                            onOpenConnect = {}, onOpenNotifications = {}, onOpenTransfers = {}, onGoOnline = {}, onOpenSettings = {},
                        )
                    },
                    bottomBar = {
                        StudioBottomPanel(AppTab.LIBRARY, {}, "test", null, true) { tint ->
                            MiniPlayer(
                                state, position, "test", onExpand = {}, onOpenConnect = {}, onTogglePlayPause = {}, onRecover = {},
                                onSeekTo = {}, onSkipNext = {}, onSkipPrevious = {}, onArtworkTint = tint,
                            )
                        }
                    },
                ) { padding ->
                    LazyColumn(Modifier.fillMaxSize(), contentPadding = padding) {
                        item { Spacer(Modifier.height(12.dp)) }
                        item { Box(Modifier.fillMaxWidth().height(48.dp).testTag("playlist").clickable { taps++ }) }
                    }
                }
            }
        }
        compose.runOnIdle {
            val inset = with(compose.density) { 24.dp.roundToPx() }
            val cutout = DisplayCutout.Builder()
                .setSafeInsets(Insets.of(inset, 0, 0, 0))
                .setBoundingRectLeft(Rect(0, 284, inset, 356))
                .build()
            val bars = WindowInsets.Builder()
                .setInsets(WindowInsets.Type.statusBars(), Insets.of(0, inset, 0, 0))
                .setInsets(WindowInsets.Type.navigationBars(), Insets.of(0, 0, 0, inset))
                .setDisplayCutout(cutout)
                .build()
            playerView.rootView.findViewById<View>(android.R.id.content).dispatchApplyWindowInsets(bars)
        }
        val row = compose.onNodeWithTag("playlist").fetchSemanticsNode().boundsInRoot
        val panel = compose.onNodeWithTag("StudioBottomPanel", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertTrue("A full playlist row must fit above the remote player: $row, $panel", row.bottom <= panel.top)
        val device = compose.onNodeWithText("Paused on Studio PC").assertIsDisplayed()
        val card = compose.onNodeWithTag("MiniPlayerCard", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val target = device.fetchSemanticsNode().boundsInRoot
        assertEquals("Keep the full row tappable", card.width, target.width, 1f)
        compose.focusSheet()
        val message = "Added to queue"
        compose.runOnIdle { notice.value = UiNotice(message, isConfirmation = true) }
        compose.onNodeWithText(message).assertIsDisplayed()
        assertEquals(row, compose.onNodeWithTag("playlist").fetchSemanticsNode().boundsInRoot)
        assertEquals(target, device.fetchSemanticsNode().boundsInRoot)
        compose.runOnIdle { notice.value = null }
        val idle = sample()
        device.performTouchInput { down(center) }
        val pressed = sample()
        val y = target.center.y.toInt()
        assertTrue(
            "The strip lights up on press",
            (target.left.toInt() until target.right.toInt()).any { x -> pressed.getPixel(x, y) != idle.getPixel(x, y) },
        )
        device.performTouchInput { cancel() }
        assertLooksLike(idle, sample())
        compose.onRoot().performTouchInput { click(row.center) }
        compose.runOnIdle { assertEquals(1, taps) }
    }

    @Test
    fun landscapeLeavesSpaceForTheTitleAndTheLibraryAroundSystemBars() {
        assertTrue(useSideBySidePlayer(560.dp, 320.dp, 0.dp, 0.dp))
        assertTrue(useSideBySidePlayer(560.dp, 320.dp, 48.dp, 24.dp))
        assertTrue(useSideBySidePlayer(560.dp, 380.dp, 24.dp, 48.dp))
        assertTrue(!useSideBySidePlayer(560.dp, 420.dp, 48.dp, 24.dp))
        assertTrue(useSideBySidePlayer(560.dp, 260.dp, 48.dp, 0.dp))
        assertTrue(useSideBySidePlayer(800.dp, 420.dp, 48.dp, 0.dp))
        assertTrue(!useSideBySidePlayer(400.dp, 400.dp, 0.dp, 0.dp))
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w800dp-h320dp-land")
    fun landscapeDividerBisectsBothHalvesOfThePanel() {
        compose.setContent {
            SoulbeetTheme {
                StudioBottomPanel(AppTab.LIBRARY, {}, "test", null, true) {
                    Box(Modifier.fillMaxWidth().height(94.dp).testTag("wide-player"))
                }
            }
        }
        fun bounds(tag: String) = compose.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val divider = bounds("PlayerDivider")
        val panel = bounds("StudioBottomPanel")
        assertEquals(panel.center.x, divider.center.x, 1f)
        val content = bounds("WidePlayerContent")
        with(compose.density) {
            assertEquals(100.dp.toPx(), content.height, 1f)
            assertEquals(14.dp.toPx(), bounds("wide-player").top - content.top, 1f)
        }
        assertEquals(content.center.y, divider.center.y, 1f)
        assertTrue(divider.height > divider.width)
    }

    @Test
    fun draggingTheVisibleRailShowsTimeUntilReleaseAndSeeksOnce() {
        val actions = showMiniPlayer()
        val rail = compose.onNodeWithTag("MiniPlayerRail", useUnmergedTree = true)
        val total = FormattingUtils.formatDurationMs(duration.value)
        compose.onNodeWithText(total, substring = true).assertDoesNotExist()
        rail.performTouchInput {
            down(percentOffset(0.25f, 0.5f))
            moveTo(center)
        }
        val preview = shownMs
        assertTrue(preview in 88_000L..92_000L)
        compose.onNodeWithText("${FormattingUtils.formatDurationMs(preview)} / $total").assertIsDisplayed()
        compose.runOnIdle { assertTrue(seeks.isEmpty()) }
        rail.performTouchInput { up() }
        compose.onNodeWithText(total, substring = true).assertDoesNotExist()
        compose.runOnIdle {
            assertEquals(listOf(preview), seeks)
            assertTrue(actions.isEmpty())
        }
    }

    @Test
    fun narrowPlayerReservesSpaceForSongInfoAndPlayback() {
        val actions = showMiniPlayer(width = 320.dp)
        compose.onNodeWithContentDescription("Devices").assertDoesNotExist()
        for (description in listOf("Favorite", "Play")) {
            compose.onNodeWithContentDescription(description).performTouchInput { click(center) }
        }
        compose.runOnIdle {
            assertEquals(listOf("FAVORITE ${track.value}", "play"), actions)
            assertTrue(seeks.isEmpty())
        }
    }

    private fun assertLooksLike(before: Bitmap, now: Bitmap) {
        val other = (0 until now.height).flatMap { y -> (0 until now.width).filter { x -> now.getPixel(x, y) != before.getPixel(x, y) }.map { x -> x to y } }
        assertTrue(
            "${other.size} other pixels in ${other.minOfOrNull { it.first }}..${other.maxOfOrNull { it.first }}, ${other.minOfOrNull { it.second }}..${other.maxOfOrNull { it.second }}",
            other.isEmpty(),
        )
    }

    private fun sample(): Bitmap {
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(300)
        return compose.runOnIdle {
            val bitmap = Bitmap.createBitmap(playerView.width, playerView.height, Bitmap.Config.ARGB_8888)
            playerView.draw(Canvas(bitmap))
            bitmap
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun swipeHighlightsTheWholeRowUntilReleaseOrCancel() {
        val actions = showMiniPlayer()
        val root = compose.onRoot()
        val art = compose.onNodeWithTag("MiniPlayerArtwork", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val title = compose.onNodeWithText("Test song", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val play = compose.onNodeWithContentDescription("Play").fetchSemanticsNode().boundsInRoot
        val card = compose.onNodeWithTag("MiniPlayerCard", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val rail = compose.onNodeWithTag("MiniPlayerRail", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val dp = compose.density.density
        val idle = sample()
        fun assertWholeRow() {
            val image = sample()
            fun lit(x: Float, y: Float) = image.getPixel(x.toInt(), y.toInt()) != idle.getPixel(x.toInt(), y.toInt())
            val y = art.center.y
            assertTrue(lit(art.left - 6 * dp, y))
            assertTrue(lit(title.right + 20 * dp, y))
            assertTrue(lit(card.right - 3 * dp, y))
            assertTrue(!lit(card.right - 1 * dp, y))
            assertTrue(!lit(art.left - 7 * dp, art.top - 5 * dp))
            assertTrue(!lit(rail.center.x, rail.center.y - 5 * dp))
        }

        root.performTouchInput { down(title.center) }
        assertWholeRow()
        root.performTouchInput { moveTo(play.center) }
        assertWholeRow()
        compose.runOnIdle { assertTrue(actions.isEmpty()) }
        root.performTouchInput { cancel() }
        assertLooksLike(idle, sample())
        compose.runOnIdle { assertTrue(actions.isEmpty()) }

        root.performTouchInput {
            down(title.center)
            moveTo(play.center)
            moveTo(title.center + Offset(10 * dp, 24 * dp))
        }
        assertWholeRow()
        root.performTouchInput { up() }
        assertLooksLike(idle, sample())
        compose.runOnIdle { assertTrue(actions.isEmpty()) }

        root.performTouchInput { down(title.center); moveTo(play.center) }
        assertWholeRow()
        root.performTouchInput { up() }
        assertLooksLike(idle, sample())
        root.performTouchInput { down(play.center); moveTo(title.center) }
        assertWholeRow()
        root.performTouchInput { up() }
        assertLooksLike(idle, sample())
        compose.runOnIdle {
            assertEquals(listOf("previous", "next"), actions)
            assertTrue(seeks.isEmpty())
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun changingTracksCancelsHeldGestures() {
        val actions = showMiniPlayer()
        val root = compose.onRoot()
        val idle = sample()
        val title = compose.onNodeWithText("Test song", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val play = compose.onNodeWithContentDescription("Play").fetchSemanticsNode().boundsInRoot
        root.performTouchInput { down(title.center); moveTo(play.center) }
        compose.runOnIdle { track.value = "second" }
        assertLooksLike(idle, sample())
        root.performTouchInput { up() }
        compose.runOnIdle { assertTrue(actions.isEmpty()) }

        val favorite = compose.onNodeWithContentDescription("Favorite").fetchSemanticsNode().boundsInRoot
        root.performTouchInput { down(favorite.center) }
        compose.runOnIdle { track.value = "third" }
        compose.waitForIdle()
        root.performTouchInput { up() }
        compose.runOnIdle { assertEquals(emptyList<String>(), actions) }
    }

    @Test
    @OptIn(ExperimentalTestApi::class)
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun miniPlayerHoverStaysOnTheVisibleTrackOrTheIndividualAction() {
        val actions = showMiniPlayer(artist = "Duo")
        // The words of a button show in a window of their own.
        val root = compose.onAllNodes(isRoot()).onFirst()
        val art = compose.onNodeWithTag("MiniPlayerArtwork", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val title = compose.onNodeWithText("Test song", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val play = compose.onNodeWithContentDescription("Play").fetchSemanticsNode().boundsInRoot
        val cast = compose.onNodeWithContentDescription("Devices").fetchSemanticsNode().boundsInRoot
        val heart = compose.onNodeWithContentDescription("Favorite").fetchSemanticsNode().boundsInRoot
        val dp = compose.density.density
        // Right of the highlight, which ends 12 dp after the title.
        val blank = Offset((title.right + 12 * dp + cast.left) / 2, art.center.y)

        val idle = sample()
        fun changed(image: Bitmap, x: Float, y: Float) =
            image.getPixel(x.toInt(), y.toInt()) != idle.getPixel(x.toInt(), y.toInt())

        root.performMouseInput { enter(title.center) }
        val track = sample()
        assertTrue(changed(track, art.left - 7 * dp, art.center.y))
        assertTrue(changed(track, art.center.x, art.top - 5 * dp))
        assertTrue(changed(track, art.center.x, art.bottom + 5 * dp))
        assertTrue(changed(track, title.right + 10 * dp, art.center.y))
        assertTrue(!changed(track, art.left - 7 * dp, art.top - 5 * dp))
        assertTrue(!changed(track, blank.x, blank.y))
        assertTrue(!changed(track, play.left + 5 * dp, play.center.y))
        root.performMouseInput { moveTo(blank) }
        assertLooksLike(idle, sample())

        val buttons = listOf(cast, heart, play)
        for (button in buttons) {
            root.performMouseInput { moveTo(button.center) }
            // The mark on the button before needs a moment to go.
            compose.mainClock.advanceTimeBy(1_000)
            val image = sample()
            assertTrue(!changed(image, art.left - 7 * dp, art.center.y))
            for (target in buttons) {
                assertEquals(
                    "${buttons.indexOf(target)} while the pointer is on ${buttons.indexOf(button)}",
                    button == target,
                    // The one of Play shows around its disc.
                    changed(image, target.left + (if (target == play) -1 else 5) * dp, target.center.y),
                )
                assertTrue(!changed(image, target.left - (if (target == play) 3 else 0) * dp, target.center.y))
            }
        }
        root.performMouseInput { exit(Offset(-1f, -1f)) }
        compose.runOnIdle { assertTrue(actions.isEmpty() && seeks.isEmpty()) }
    }

    @Test
    @OptIn(ExperimentalTestApi::class)
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun longSongLeavesSpaceBeforeTheFirstAction() {
        val song = "A song with a title that extends beyond the entire screen"
        showMiniPlayer(width = 372.dp, name = song)
        val root = compose.onRoot()
        val title = compose.onNodeWithText(song, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val cast = compose.onNodeWithContentDescription("Devices").fetchSemanticsNode().boundsInRoot
        val scale = compose.density.density
        assertTrue("Text must reserve an inset before the first button", cast.left - title.right >= 13 * scale)
        val idle = sample()
        root.performMouseInput { enter(title.center) }
        compose.mainClock.advanceTimeBy(300)
        val hovered = sample()
        val y = cast.center.y.toInt()
        val end = (0 until hovered.width).last { x -> hovered.getPixel(x, y) != idle.getPixel(x, y) }
        assertTrue(end in (title.right + 10 * scale).toInt() until cast.left.toInt())
        root.performMouseInput { moveTo(Offset(cast.left - scale, cast.center.y)) }
        compose.mainClock.advanceTimeBy(300)
        assertLooksLike(idle, sample())
    }

    @Test
    fun miniPlayerControlsDoNotSeekOrExpand() {
        val actions = showMiniPlayer(width = 360.dp)
        for (description in listOf("Devices", "Favorite", "Play")) {
            compose.onNodeWithContentDescription(description).performTouchInput { click(center) }
        }
        compose.runOnIdle {
            assertEquals(listOf("connect", "FAVORITE ${track.value}", "play"), actions)
            assertTrue(seeks.isEmpty())
        }
    }

    @Test
    fun miniPlayerSeeksOnItsBarAndKeepsTitleSwipeAndTapActions() {
        val actions = showMiniPlayer()
        slider.performTouchInput { swipe(percentOffset(0.25f, 0.5f), percentOffset(0.75f, 0.5f)) }
        slider.performTouchInput { click(center) }
        compose.runOnIdle {
            assertTrue(actions.isEmpty())
            assertEquals(2, seeks.size)
            assertTrue(seeks.first() in 128_000L..142_000L)
            assertTrue(seeks.last() in 88_000L..92_000L)
        }
        val title = compose.onNodeWithText("Test song", useUnmergedTree = true)
        title.performTouchInput { swipe(center, center + Offset(168.dp.toPx(), 0f)) }
        title.performTouchInput { click() }
        compose.runOnIdle {
            assertEquals(listOf("previous", "expand"), actions)
            assertEquals(2, seeks.size)
        }
    }

    @Test
    fun verticalDragOnSeekBarScrollsShortPlayerDetailsWithoutSeeking() {
        compose.setContent {
            SoulbeetTheme {
                Column(Modifier.height(64.dp).verticalScroll(rememberScrollState())) {
                    PlaybackSeekBar("first", null, position, duration.value, { seeks.add(it) })
                    Spacer(Modifier.height(120.dp))
                    Box(Modifier.fillMaxWidth().height(8.dp).testTag("lastItem"))
                }
            }
        }
        val before = compose.onNodeWithTag("lastItem").fetchSemanticsNode().positionInRoot.y
        slider.performTouchInput {
            down(center)
            moveTo(center + Offset(10.dp.toPx(), -18.dp.toPx()))
            moveTo(center + Offset(10.dp.toPx(), -70.dp.toPx()))
            up()
        }
        val after = compose.onNodeWithTag("lastItem").fetchSemanticsNode().positionInRoot.y
        assertTrue(after < before)
        compose.runOnIdle { assertTrue(seeks.isEmpty()) }
    }

    @Test
    fun rotationThroughZeroWidthRestoresAllTabs() {
        val width = mutableStateOf(0.dp)
        compose.setContent {
            SoulbeetTheme {
                SoulbeetBottomNavigationBar(AppTab.HOME, {}, Modifier.width(width.value))
            }
        }
        compose.runOnIdle { width.value = 320.dp }
        listOf("Home", "Discover", "Search", "Library").forEach {
            compose.onNodeWithText(it).assertIsDisplayed()
        }
    }

    @Test
    fun cancelledDragDoesNotSeek() {
        showPlayerBar()
        slider.performTouchInput {
            down(center)
            moveTo(centerRight)
            cancel()
        }
        assertEquals(position.value, shownMs)
        compose.runOnIdle { assertTrue(seeks.isEmpty()) }
    }

    @Test
    fun releaseAfterChangingTrackOrPlayerDoesNotSeekTheNewSong() {
        showPlayerBar()
        slider.performTouchInput {
            down(center)
            moveTo(centerRight)
        }
        compose.runOnIdle { track.value = "next" }
        slider.performTouchInput { up() }
        slider.performTouchInput {
            down(center)
            moveTo(centerRight)
        }
        compose.runOnIdle { device.value = "kitchen" }
        slider.performTouchInput { up() }
        compose.runOnIdle { assertTrue(seeks.isEmpty()) }
    }

    @Test
    fun supportsAccessibleSeekingAndDisablesSeekingWithoutDuration() {
        showPlayerBar()
        slider.performSemanticsAction(SemanticsActions.SetProgress) { it(90_000f) }
        compose.runOnIdle {
            assertEquals(listOf(90_000L), seeks)
            duration.value = 0L
        }
        slider.assertIsNotEnabled().performTouchInput { click(center) }
        compose.runOnIdle {
            assertEquals(listOf(90_000L), seeks)
            duration.value = 120_000L
        }
        slider.assertIsEnabled().performTouchInput { click(center) }
        compose.runOnIdle {
            assertEquals(2, seeks.size)
            assertTrue(seeks.last() in 59_000L..61_000L)
        }
    }
}
