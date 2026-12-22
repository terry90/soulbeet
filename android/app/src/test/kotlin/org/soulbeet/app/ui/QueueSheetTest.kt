package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.SystemClock
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.SaveQueueUi
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.queueState
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.app.ui.screens.QueueSheet

/** SOULBEET_SCREENSHOT_DIR saves the sheet in its states. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class QueueSheetTest {
    @get:Rule val compose = createComposeRule()

    private val whole = queueState(
        listOf("Opener", "Moth Lantern", "Cold Frame", "Wisteria", "Greenhouse Radio", "Driftwood"),
        playing = 1,
        endless = setOf("Driftwood"),
    )
    private var state by mutableStateOf(whole)
    private val asked = mutableListOf<String>()

    /** Puts the songs in another order, as the player does after a move. */
    private fun move(from: Int, to: Int) {
        asked += "move $from $to"
        val titles = state.queueTracks.map { it.title }.toMutableList()
        titles.add(to, titles.removeAt(from))
        state = queueState(titles, titles.indexOf("Moth Lantern"), setOf("Driftwood"))
    }

    private fun show(initial: AppUiState = whole) {
        state = initial
        compose.setContent {
            SoulbeetTheme {
                QueueSheet(
                    state = state,
                    artAuthority = "test.art",
                    actions = QueueActions(
                        onPlay = { asked += "play $it" },
                        onRemove = { asked += "remove $it" },
                        onMove = ::move,
                        onPromote = { asked += "promote $it" },
                        onClearUpNext = { asked += "clear" },
                        onUndo = { asked += "undo $it" },
                        onOpenSave = { asked += "save" },
                        onSave = { asked += "save as $it" },
                        onSetEndlessFeel = { asked += it },
                        onRefreshEndless = { asked += "refresh" },
                    ),
                    onDismissNotice = {},
                    onDismiss = {},
                )
            }
        }
        compose.focusSheet()
    }

    private fun text(id: Int, vararg args: Any) = RuntimeEnvironment.getApplication().getString(id, *args)

    private fun titleTop(title: String) = compose.onNodeWithText(title, useUnmergedTree = true).getUnclippedBoundsInRoot().top

    private fun assertEdge(what: String, wanted: Dp, actual: Dp) =
        assertEquals(what, wanted.value, actual.value, 0.6f)

    private val width get() = RuntimeEnvironment.getApplication().resources.configuration.screenWidthDp.dp

    @Test
    fun titlesNumbersAndLengthsShareTheirLines() {
        show()
        for (title in listOf("Moth Lantern", "Cold Frame", "Driftwood", "Opener")) {
            val name = compose.onNodeWithText(title, useUnmergedTree = true).getUnclippedBoundsInRoot()
            assertEdge("$title starts", 84.dp, name.left)
        }
        for (length in compose.onAllNodesWithText("03:47", useUnmergedTree = true).fetchSemanticsNodes()) {
            assertEquals(width.value - 28f, length.boundsInRoot.right / 2, 0.6f)
        }
        val before = titleTop("Cold Frame")
        save("queue")
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        assertEquals("Edit moves nothing", before, titleTop("Cold Frame"))
        compose.onNodeWithText(text(R.string.player_clear_up_next)).assertIsDisplayed()
        val handle = compose.onNodeWithContentDescription(text(R.string.player_move_song, "Cold Frame")).getUnclippedBoundsInRoot()
        assertEdge("handle", 26.dp, handle.left)
        assertTrue("$handle", handle.width >= 48.dp && handle.height >= 48.dp)
        val minus = compose.onNodeWithContentDescription(removeName("Cold Frame")).getUnclippedBoundsInRoot()
        assertEdge("minus", width - 10.dp, minus.right)
        assertTrue("$minus", minus.width >= 48.dp && minus.height >= 48.dp)
        val done = compose.onNodeWithText(text(R.string.modal_done)).getUnclippedBoundsInRoot()
        assertEdge("Done ends", width - 16.dp, done.right)
        save("queue-edit")
    }

    private fun removeName(title: String) = text(R.string.player_remove_track_from_queue_aria, title)

    @Test
    fun aDraggedRowIsDroppedBetweenTheOthersAndTakesPlaceThere() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        val handle = compose.onNodeWithContentDescription(text(R.string.player_move_song, "Cold Frame"))
        val step = with(compose.density) { 64.dp.toPx() }
        handle.performTouchInput {
            down(center)
            // The finger has to pass this far before it drags.
            moveBy(Offset(0f, viewConfiguration.touchSlop))
            moveBy(Offset(0f, step / 2))
            moveBy(Offset(0f, step + 4))
        }
        compose.waitForIdle()
        save("queue-drag")
        assertTrue(asked.isEmpty())
        handle.performTouchInput { up() }
        compose.waitForIdle()
        assertEquals(listOf("move 2 3"), asked)
        assertTrue(titleTop("Wisteria") < titleTop("Cold Frame"))
        assertTrue(titleTop("Cold Frame") < titleTop("Greenhouse Radio"))
        // A drag is not a tap: the dialog stays closed.
        compose.onNodeWithText(text(R.string.player_move_up)).assertDoesNotExist()
    }

    @Test
    fun aDragThatEndsWhereItBeganMovesNothing() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        compose.onNodeWithContentDescription(text(R.string.player_move_song, "Wisteria")).performTouchInput {
            down(center); moveBy(Offset(0f, 60f)); moveBy(Offset(0f, -60f)); up()
        }
        compose.waitForIdle()
        assertTrue("$asked", asked.isEmpty())
        compose.onNodeWithText("Wisteria", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun theDialogMovesOneStepAtATimeAndStopsAtTheEnds() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        compose.onNodeWithContentDescription(text(R.string.player_move_song, "Cold Frame")).performClick()
        compose.waitForIdle()
        save("queue-move")
        compose.onNodeWithText(text(R.string.player_move_up)).assertIsNotEnabled()
        compose.onNodeWithText(text(R.string.player_move_down)).performClick()
        compose.onNodeWithText(text(R.string.player_move_down)).performClick()
        assertEquals(listOf("move 2 3", "move 3 4"), asked)
        compose.onNodeWithText(text(R.string.player_move_down)).assertIsNotEnabled()
        compose.onNodeWithText(text(R.string.player_move_up)).assertIsEnabled()
        compose.onAllNodesWithContentDescription(text(R.string.player_song_place, "Cold Frame", 5, 6))[0].assertExists()
        compose.onNodeWithText(text(R.string.player_add_to_up_next)).assertDoesNotExist()
    }

    @Test
    fun removeNamesTheRightCopyAndTheNoticeOffersUndo() {
        show(queueState(listOf("Cold Frame", "Moth Lantern", "Cold Frame"), playing = 1))
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        compose.onAllNodesWithContentDescription(removeName("Cold Frame"))[0].performClick()
        assertEquals(listOf("remove 2"), asked)
        compose.runOnIdle { state = state.copy(undoNotice = notice(UndoMessage.Text(R.string.player_removed_song, "Cold Frame"))) }
        compose.onNodeWithText(text(R.string.player_removed_song, "Cold Frame")).assertIsDisplayed()
        compose.onNodeWithText(text(R.string.modal_undo)).performClick()
        assertEquals("undo queue:1", asked.last())
    }

    private fun notice(message: UndoMessage) = UndoNotice("queue:1", message, SystemClock.elapsedRealtime() + 4_000)

    @Test
    fun clearingUpNextLeavesTheSheetAsHighAsItWas() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        val top = titleTop("Moth Lantern")
        compose.onNodeWithText(text(R.string.player_clear_up_next)).performClick()
        assertEquals(listOf("clear"), asked)
        compose.mainClock.autoAdvance = false
        compose.runOnIdle {
            state = queueState(listOf("Opener", "Moth Lantern"), playing = 1)
                .copy(undoNotice = notice(UndoMessage.Count(R.plurals.player_cleared_songs, 4)))
        }
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(500)
        assertEquals(top, titleTop("Moth Lantern"))
        compose.onNodeWithText(text(R.string.player_clear_up_next)).assertIsNotEnabled()
        save("queue-cleared")
    }

    @Test
    fun theLastSongIsNeverUnderTheNotice() {
        val many = listOf("Moth Lantern") + (2..40).map { "Song $it" }
        show(queueState(many, playing = 0).copy(undoNotice = notice(UndoMessage.Text(R.string.player_removed_song, "Cold Frame"))))
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasContentDescription(text(R.string.player_endless_toggle_aria)))
        compose.onNode(hasScrollToIndexAction()).performTouchInput {
            down(center); moveBy(Offset(0f, -900f)); moveBy(Offset(0f, -900f)); up()
        }
        val endless = compose.onNodeWithContentDescription(text(R.string.player_endless_toggle_aria)).getUnclippedBoundsInRoot()
        val undo = compose.onNodeWithText(text(R.string.modal_undo)).getUnclippedBoundsInRoot()
        assertTrue("$endless above $undo", endless.bottom < undo.top)
    }

    @Test
    fun endlessOpensItsStylesBelowItsRow() {
        show()
        val row = titleTop(text(R.string.player_endless_label))
        compose.onNodeWithText(text(R.string.player_refresh_songs)).assertDoesNotExist()
        compose.onNodeWithText(text(R.string.player_endless_label)).performClick()
        assertEquals(row, titleTop(text(R.string.player_endless_label)))
        save("queue-endless")
        compose.onNodeWithText(text(R.string.android_endless_feel_adventurous)).performClick()
        compose.onNodeWithText(text(R.string.player_refresh_songs)).performClick()
        assertEquals(listOf("adventurous", "refresh"), asked)
        compose.runOnIdle { state = state.copy(playback = state.playback.copy(endlessLoading = true)) }
        compose.onNodeWithText(text(R.string.player_refresh_songs)).performClick()
        assertEquals("one search at a time", listOf("adventurous", "refresh"), asked)
        assertEquals("the line of the style says it", row, titleTop(text(R.string.player_endless_label)))
    }

    @Test
    fun anEmptyQueueSaysWhatFillsIt() {
        show(AppUiState())
        compose.onNodeWithText(text(R.string.player_queue_empty_title)).assertIsDisplayed()
        compose.onNodeWithText(text(R.string.player_queue_empty_hint)).assertIsDisplayed()
        compose.onNodeWithText(text(R.string.modal_edit)).assertDoesNotExist()
        save("queue-empty")
    }

    @Test
    fun aFailedSaveKeepsTheNameForAnotherTry() {
        show(whole.copy(saveQueue = SaveQueueUi(listOf("a", "b"))))
        compose.onNodeWithContentDescription(text(R.string.playlists_name_label)).performTextReplacement("Evening")
        compose.onNodeWithText(text(R.string.settings_save)).performClick()
        assertEquals(listOf("save as Evening"), asked)
        compose.runOnIdle { state = state.copy(saveQueue = state.saveQueue?.copy(saving = true)) }
        // The button stays as it is and sends nothing twice.
        compose.onNodeWithText(text(R.string.modal_saving)).assertIsEnabled().performClick()
        assertEquals(listOf("save as Evening"), asked)
        compose.runOnIdle { state = state.copy(saveQueue = SaveQueueUi(listOf("a", "b"), error = "Soulbeet did not answer")) }
        compose.onNodeWithText("Soulbeet did not answer").assertIsDisplayed()
        save("queue-save")
        compose.onNodeWithText(text(R.string.modal_retry)).performClick()
        assertEquals("save as Evening", asked.last())
    }

    private fun assertToolbarFits(saveInWords: Boolean) {
        val save = text(R.string.playlists_save_playlist_btn)
        val named: SemanticsNodeInteraction =
            if (saveInWords) compose.onNodeWithText(save) else compose.onNodeWithContentDescription(save)
        named.assertIsDisplayed()
        val count = RuntimeEnvironment.getApplication().resources.getQuantityString(R.plurals.player_song_count, 6, 6)
        assertTrue(compose.onNodeWithText(count).getUnclippedBoundsInRoot().right < named.getUnclippedBoundsInRoot().left)
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        val clear = compose.onNodeWithText(text(R.string.player_clear_up_next)).assertIsDisplayed().getUnclippedBoundsInRoot()
        val done = compose.onNodeWithText(text(R.string.modal_done)).getUnclippedBoundsInRoot()
        assertTrue("$clear before $done", clear.right <= done.left)
        assertEquals("one line", clear.top.value, done.top.value, 1f)
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aNarrowPhoneHoldsTheToolbar() {
        show()
        assertToolbarFits(saveInWords = true)
        save("queue-320")
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun longWordsGiveWayOnANarrowPhone() {
        show()
        save("queue-de-320")
        assertToolbarFits(saveInWords = false)
        save("queue-edit-de-320")
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theLongestWordsFitToo() {
        show()
        assertToolbarFits(saveInWords = false)
        save("queue-edit-ru-320")
    }

    @Test
    fun largeLettersPutTheButtonsBelowTheCount() {
        RuntimeEnvironment.setFontScale(2f)
        show()
        val edit = compose.onNodeWithText(text(R.string.modal_edit)).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("$edit", edit.right <= width - 16.dp)
        save("queue-large")
    }

    private fun save(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        compose.waitForIdle()
        val bitmap = compose.runOnIdle {
            val views = WindowInspector.getGlobalWindowViews()
            val screen = views.maxBy { it.height }
            val bitmap = Bitmap.createBitmap(screen.width, screen.height, Bitmap.Config.ARGB_8888)
            val canvas = Canvas(bitmap)
            for (view in views) {
                val params = view.layoutParams as WindowManager.LayoutParams
                val isDialog = params.type == WindowManager.LayoutParams.TYPE_APPLICATION && view.height < screen.height
                if (isDialog) canvas.drawColor(0x99000000.toInt())
                canvas.save()
                if (isDialog) {
                    canvas.translate((screen.width - view.width) / 2f, (screen.height - view.height) / 2f)
                } else {
                    canvas.translate(params.x.toFloat(), params.y.toFloat())
                }
                view.draw(canvas)
                canvas.restore()
            }
            bitmap
        }
        File(dir).mkdirs()
        File(dir, "android-$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
}
