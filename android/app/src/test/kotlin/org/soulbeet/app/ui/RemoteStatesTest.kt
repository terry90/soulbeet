package org.soulbeet.app.ui

import android.os.SystemClock
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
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
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.UiNotice
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.MediaPlaybackUiState

/** What the phone says while it controls a TV. SOULBEET_SCREENSHOT_DIR saves each state. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class RemoteStatesTest {
    @get:Rule val compose = createComposeRule()

    private val app get() = RuntimeEnvironment.getApplication()
    private val song = MediaPlaybackUiState(
        currentTrackId = "there", title = "Winter Nocturne", artist = "Luma Drift", coverArtId = "drive",
        isPlaying = true, playWhenReady = true, durationMs = 180_000L, isPendingDiscovery = true,
    )
    private val state = mutableStateOf(AppUiState(isBooting = false))

    private fun there(playback: MediaPlaybackUiState, away: Boolean = false): AppUiState {
        val shown = buildPlaybackSnapshotFromState(playback, 45_000L, emptyList(), 0.7f, false, false, FfiConnectRepeatMode.OFF)
        val tv = FfiConnectDevice("tv", "Living room", FfiDevicePlatform.ANDROID, true, 100L, shown)
        val devices = if (away) emptyList() else listOf(tv)
        return AppUiState(
            isBooting = false,
            connectState = FfiConnectState(!away, devices, "tv".takeUnless { away }, devices.associate { it.deviceId to shown }),
            controlledDeviceId = "tv",
            awayDevice = tv.takeIf { away },
        )
    }

    private fun word(@StringRes id: Int, vararg of: Any) = app.getString(id, *of)

    private fun show() {
        cachePlayerTestArtwork()
        compose.setContent {
            val shown = state.value
            val pb = shown.effectivePlayback
            CompositionLocalProvider(LocalSongDecisions provides SongDecisions { _, _ -> }) {
                SoulbeetTheme {
                    StudioScaffold(
                        topBar = {},
                        bottomBar = {
                            StudioBottomPanel(AppTab.LIBRARY, {}, "test.art", pb.coverArtId, pb.currentTrackId != null) { tint ->
                                MiniPlayer(
                                    shown, MutableStateFlow(45_000L), "test.art", onExpand = {}, onOpenConnect = {},
                                    onTogglePlayPause = {}, onRecover = {}, onSeekTo = {}, onSkipNext = {}, onSkipPrevious = {},
                                    onArtworkTint = tint,
                                )
                            }
                        },
                    ) { page ->
                        Box(Modifier.fillMaxSize(), Alignment.BottomCenter) {
                            UndoNoticeBar(shown.undoNotice, {}, Modifier.undoNoticePlace(page))
                        }
                    }
                    FloatingNotice(shown.notice) {}
                }
            }
        }
    }

    private fun place(@StringRes name: Int) = compose.onNodeWithContentDescription(word(name)).getUnclippedBoundsInRoot()

    private fun says(sentence: String) {
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(sentence, useUnmergedTree = true).assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        val shown = layouts.single()
        assertFalse("the end is missing: $sentence", shown.didOverflowHeight || shown.isLineEllipsized(shown.lineCount - 1))
    }

    private fun every(name: String) {
        state.value = there(song)
        show()
        fun draw(shot: String, next: AppUiState) {
            compose.runOnIdle { state.value = next }
            compose.waitForIdle()
            compose.saveScreen("$shot$name")
        }
        draw("remote", there(song))
        val drop = place(R.string.player_drop)
        val keep = place(R.string.player_keep)
        for (at in listOf(drop, keep)) {
            assertTrue("a target for a finger: $at", (at.right - at.left).value >= 44f && (at.bottom - at.top).value >= 44f)
        }

        draw("away", there(song, away = true))
        assertEquals("nothing moves", listOf(drop, keep), listOf(place(R.string.player_drop), place(R.string.player_keep)))
        compose.onNodeWithContentDescription(word(R.string.player_connect_reconnecting, "Living room")).assertIsDisplayed()

        val refused = word(R.string.player_connect_not_reached, "Living room")
        draw("refused", there(song, away = true).copy(notice = UiNotice(refused, isError = true)))
        says(refused)
        assertEquals(drop, place(R.string.player_drop))

        val own = song.copy(isPendingDiscovery = false)
        draw("kept", there(own))
        compose.onNodeWithContentDescription(word(R.string.player_drop)).assertDoesNotExist()
        draw("kept-away", there(own, away = true))

        val dropped = word(R.string.undo_dropped, song.title)
        val undo = UndoNotice("drop:there", UndoMessage.Text(R.string.undo_dropped, song.title), SystemClock.elapsedRealtime() + 4_000)
        val next = song.copy(currentTrackId = "next", title = "Snowline Telemetry", artist = "Cinder Vale")
        draw("dropped", there(next).copy(undoNotice = undo))
        says(dropped)
        draw("undone", there(song).copy(notice = UiNotice(word(R.string.undo_restored, song.title), isConfirmation = true)))
        says(word(R.string.undo_restored, song.title))
        draw("in-discover", there(next).copy(notice = UiNotice(word(R.string.undo_back_in_discover, song.title), isConfirmation = true)))
        says(word(R.string.undo_back_in_discover, song.title))

        val lost = word(R.string.player_connect_lost, "Living room")
        draw("lost", AppUiState(isBooting = false, notice = UiNotice(lost)))
        says(lost)
    }

    @Test
    fun english() = every("")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun germanOnANarrowPhone() = every("-de")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun russianOnANarrowPhone() = every("-ru")

    @Test
    @Config(fontScale = 2f)
    fun largeText() = every("-large")
}
