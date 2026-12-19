package org.soulbeet.app.ui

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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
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
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.PlaybackSeekBar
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

    private fun showMiniPlayer(width: Dp = 390.dp): List<String> {
        val actions = mutableListOf<String>()
        val playback = MediaPlaybackUiState(currentTrackId = "song", title = "Test song", durationMs = 180_000L)
        compose.setContent {
            SoulbeetTheme {
                MiniPlayer(
                    state = AppUiState(playback = playback),
                    playbackPositionMs = position,
                    artAuthority = "test",
                    onExpand = { actions.add("expand") },
                    onOpenConnect = { actions.add("connect") },
                    onTogglePlayPause = { actions.add("play") },
                    onSkipNext = { actions.add("next") },
                    onSkipPrevious = { actions.add("previous") },
                    onSeekTo = { seeks.add(it) },
                    onContextAction = { actions.add("favorite") },
                    modifier = Modifier.width(width).padding(top = 96.dp),
                )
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
                                onExpand = {}, onOpenConnect = {}, onTogglePlayPause = {},
                                onSeekTo = { seeks.add(it) },
                                onSkipNext = {}, onSkipPrevious = {}, onContextAction = {},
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
    @Config(sdk = [34], qualifiers = "en-w800dp-h320dp-land")
    fun landscapeDividerBisectsBothHalvesOfThePanel() {
        compose.setContent {
            SoulbeetTheme {
                StudioBottomPanel(AppTab.LIBRARY, {}, "test", null, true) {
                    Box(Modifier.fillMaxWidth().height(94.dp))
                }
            }
        }
        fun bounds(tag: String) = compose.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val divider = bounds("PlayerDivider")
        val panel = bounds("StudioBottomPanel")
        assertEquals(panel.center.x, divider.center.x, 1f)
        assertEquals(bounds("WidePlayerContent").center.y, divider.center.y, 1f)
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
        compose.onNodeWithContentDescription("Connect devices").assertDoesNotExist()
        for (description in listOf("Favorite", "Play")) {
            compose.onNodeWithContentDescription(description).performTouchInput { click(center) }
        }
        compose.runOnIdle {
            assertEquals(listOf("favorite", "play"), actions)
            assertTrue(seeks.isEmpty())
        }
    }

    @Test
    fun miniPlayerControlsDoNotSeekOrExpand() {
        val actions = showMiniPlayer(width = 360.dp)
        for (description in listOf("Connect devices", "Favorite", "Play")) {
            compose.onNodeWithContentDescription(description).performTouchInput { click(center) }
        }
        compose.runOnIdle {
            assertEquals(listOf("connect", "favorite", "play"), actions)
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
