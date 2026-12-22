package org.soulbeet.app.ui.components

import android.os.SystemClock
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.R
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.data.UndoHost
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.ContainerDetailSheet

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class UndoNoticeBarTest {
    @get:Rule val compose = createComposeRule()

    private val pressed = mutableListOf<String>()

    private fun notice(title: String, restsMs: Long = 0L) = SystemClock.elapsedRealtime().let { now ->
        UndoNotice("drop:$title", UndoMessage.Text(R.string.player_removed_song, title), now + 4_000, now + restsMs)
    }

    private var shown by mutableStateOf<UndoNotice?>(null)

    /** The notice over a place that can be pressed, as the minus of a row can. */
    private fun show(first: UndoNotice) {
        shown = first
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
                    Box(Modifier.testTag("under").fillMaxWidth().height(48.dp).clickable { pressed += "under" })
                    UndoNoticeBar(shown, onUndo = { pressed += it })
                }
            }
        }
        compose.waitForIdle()
        compose.mainClock.autoAdvance = false
    }

    private fun after(ms: Long) = compose.mainClock.advanceTimeBy(ms)

    private fun change(to: UndoNotice?) {
        compose.runOnIdle { shown = to }
        compose.waitForIdle()
    }

    @Test
    fun aPressThatComesTooLateReachesNothing() {
        show(notice("Cold Frame"))
        compose.onNodeWithText("Undo").performClick()
        change(null)
        after(100)
        compose.onNodeWithText("Undo").assertDoesNotExist()
        compose.onNodeWithTag("under").performClick()
        after(300)
        compose.onNodeWithTag("under").performClick()
        assertEquals(listOf("drop:Cold Frame"), pressed)
        after(200)
        compose.onNodeWithTag("under").performClick()
        assertEquals(listOf("drop:Cold Frame", "under"), pressed)
    }

    @Test
    fun theNoticeBehindItRestsTooAndANewOneOnTopDoesNot() {
        show(notice("Cold Frame"))
        change(notice("Wisteria"))
        after(20)
        compose.onNodeWithText("Undo").performClick()
        assertEquals(listOf("drop:Wisteria"), pressed)
        change(notice("Cold Frame", restsMs = UndoHost.PLACE_REST_MS))
        after(20)
        compose.onNodeWithText("Undo").performClick()
        assertEquals("meant for the one before", 1, pressed.size)
        after(UndoHost.PLACE_REST_MS)
        compose.onNodeWithText("Undo").performClick()
        assertEquals(listOf("drop:Wisteria", "drop:Cold Frame"), pressed)
    }

    @Test
    fun itsWordsAreAsFarFromBothEdges() {
        show(notice("Cold Frame"))
        val card = compose.onNodeWithTag("under").getUnclippedBoundsInRoot()
        val message = compose.onNodeWithText("Cold Frame", substring = true, useUnmergedTree = true).getUnclippedBoundsInRoot()
        val undo = compose.onNodeWithText("Undo", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals((message.left - card.left).value, (card.right - undo.right).value, 0.6f)
    }

    private val album = ContainerDetailUi(
        id = "night-garden", kind = ContainerKind.ALBUM, title = "Night Garden", subtitle = "Hollow Pines",
        comment = null, coverArtId = null, pinTarget = null, isPinned = false,
        tracks = List(3) { buildFallbackFfiTrack("$it", "Song $it", "Hollow Pines", "Night Garden", null, 252000uL) },
    )

    @Test
    fun onlyTheWindowInFrontShowsTheNotice() {
        val open = AppUiState(undoNotice = notice("Cold Frame"))
        fun places(state: AppUiState) = UndoPlace.entries.filter { state.undoNoticeAt(it) != null }
        assertEquals(listOf(UndoPlace.Page), places(open))
        assertEquals(listOf(UndoPlace.NowPlaying), places(open.copy(showNowPlayingSheet = true)))
        assertEquals(listOf(UndoPlace.Queue), places(open.copy(showNowPlayingSheet = true, showQueueSheet = true)))
        assertEquals(listOf(UndoPlace.Container), places(open.copy(selectedContainer = album)))
        assertNull(AppUiState().undoNoticeAt(UndoPlace.Page))
    }

    @Test
    fun aSongDroppedFromAnAlbumCanBeTakenBackThere() {
        val state = AppUiState(selectedContainer = album, undoNotice = notice("Song 1"))
        compose.setContent {
            SoulbeetTheme {
                ContainerDetailSheet(
                    detail = album, state = state, artAuthority = "test.art", onDismiss = {}, onPlayAll = {},
                    onPlayIndex = {}, onTogglePin = {}, onStarTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
                    onShareAlbum = {}, onRemoveFromPlaylist = {}, onRemoveFromLibrary = {},
                    onRenamePlaylist = { _, _ -> }, onDeletePlaylist = { false }, onUndo = { pressed += it },
                )
            }
        }
        compose.onNodeWithText("Undo").assertIsDisplayed().performClick()
        assertEquals(listOf("drop:Song 1"), pressed)
    }
}
