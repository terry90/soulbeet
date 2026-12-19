package org.soulbeet.app.ui

import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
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
import org.soulbeet.app.AppUiState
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

    @Test
    fun miniPlayerSeeksOnItsBarAndKeepsTitleSwipeAndTapActions() {
        val actions = mutableListOf<String>()
        val playback = MediaPlaybackUiState(currentTrackId = "song", title = "Test song", durationMs = 180_000L)
        compose.setContent {
            SoulbeetTheme {
                FloatingMiniPlayer(
                    state = AppUiState(playback = playback),
                    playbackPositionMs = position,
                    artAuthority = "test",
                    onExpand = { actions.add("expand") },
                    onOpenConnect = {},
                    onTogglePlayPause = {},
                    onSkipNext = { actions.add("next") },
                    onSkipPrevious = { actions.add("previous") },
                    onSeekTo = { seeks.add(it) },
                    onContextAction = {},
                )
            }
        }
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
