package org.soulbeet.app.ui

import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.SystemClock
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import java.io.File
import java.time.Duration
import java.util.Locale
import kotlin.math.abs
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
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.SaveQueueUi
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.queueState
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.app.ui.screens.QueueContent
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
        val moved = titles.removeAt(from)
        titles.add(to, moved)
        // An Endless song that goes up is a queued one from then on.
        state = queueState(titles, titles.indexOf("Moth Lantern"), setOf("Driftwood") - moved)
    }

    private val actions = QueueActions(
        onPlay = { asked += "play $it" },
        onRemove = { asked += "remove $it" },
        onMove = ::move,
        onPromote = { asked += "promote $it" },
        onClearUpNext = { asked += "clear" },
        onUndo = { asked += "undo $it" },
        onOpenSave = { asked += "save" },
        onSave = { asked += "save as $it" },
        onSetEndless = { asked += "endless $it" },
        onSetEndlessFeel = { asked += it },
        onRefreshEndless = { asked += "refresh" },
    )

    private fun show(initial: AppUiState = whole) {
        state = initial
        compose.setContent {
            SoulbeetTheme {
                QueueSheet(
                    state = state,
                    artAuthority = "test.art",
                    actions = actions,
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
        compose.onNodeWithText(text(R.string.player_queue_place, 5, 6)).assertIsDisplayed()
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

    @Test
    fun theDialogKeepsItsRowsWhenAnEndlessSongIsQueued() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        compose.onNodeWithContentDescription(text(R.string.player_move_song, "Driftwood")).performClick()
        val add = compose.onNodeWithText(text(R.string.player_add_to_up_next))
        val up = compose.onNodeWithText(text(R.string.player_move_up))
        add.assertIsEnabled()
        save("queue-move-endless")
        val rows = listOf(add, up).map { it.getUnclippedBoundsInRoot() }
        up.performClick()
        assertEquals(listOf("move 5 4"), asked)
        add.assertIsNotEnabled()
        assertEquals(rows, listOf(add, up).map { it.getUnclippedBoundsInRoot() })
        compose.onNodeWithText(text(R.string.player_queue_place, 5, 6)).assertIsDisplayed()
        // Another song plays: the place follows, the dialog stays.
        compose.runOnIdle { state = queueState(state.queueTracks.map { it.title }, playing = 2) }
        up.assertIsDisplayed()
        compose.runOnIdle { state = queueState(listOf("Opener", "Moth Lantern"), playing = 1) }
        up.assertDoesNotExist()
    }

    @Test
    fun theIconsAndWordsOfTheDialogStandOnItsLines() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        compose.onNodeWithContentDescription(text(R.string.player_move_song, "Cold Frame")).performClick()
        val place = compose.onNodeWithText(text(R.string.player_queue_place, 3, 6)).getUnclippedBoundsInRoot()
        val word = compose.onNodeWithText(text(R.string.player_move_down), useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEdge("a word after the icon", place.left + 29.dp, word.left)
    }

    /** The queue without its window, used with a keyboard. */
    @OptIn(ExperimentalComposeUiApi::class)
    private fun showForKeyboard(initial: AppUiState = whole, mode: InputMode = InputMode.Keyboard) {
        state = initial
        val keyboard = object : InputModeManager {
            override val inputMode = mode

            override fun requestInputMode(inputMode: InputMode) = inputMode == mode
        }
        compose.setContent {
            SoulbeetTheme {
                CompositionLocalProvider(LocalInputModeManager provides keyboard) {
                    QueueContent(state, "test.art", QueueActions(onRemove = ::remove, onPromote = ::promote, onUndo = { state = initial }))
                }
            }
        }
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
    }

    /** Takes a song away, as the player does. */
    private fun remove(index: Int) {
        val titles = state.queueTracks.map { it.title }
        val left = titles.filterIndexed { at, _ -> at != index }
        state = queueState(left, left.indexOf("Moth Lantern"), setOf("Driftwood"))
            .copy(undoNotice = notice(UndoMessage.Text(R.string.player_removed_song, titles[index])))
    }

    private fun promote(index: Int) {
        val titles = state.queueTracks.map { it.title }
        state = queueState(titles, titles.indexOf("Moth Lantern"), setOf("Driftwood") - titles[index])
    }

    private fun minus(title: String) = compose.onNodeWithContentDescription(removeName(title))

    @Test
    fun theKeyboardGoesOnInThePartItRemovedFrom() {
        showForKeyboard()
        minus("Cold Frame").performClick()
        minus("Wisteria").assertIsFocused()
        minus("Greenhouse Radio").performClick()
        minus("Wisteria").assertIsFocused()
        minus("Wisteria").performClick()
        // Up next is empty now. The next minus would belong to Endless, the one before to the playing song.
        val done = compose.onNodeWithText(text(R.string.modal_done))
        done.assertIsFocused()
        minus("Opener").performClick()
        done.assertIsFocused()
        compose.onNodeWithText(text(R.string.modal_undo)).performClick()
        compose.onNode(isFocused() and hasText("Opener")).assertExists()
    }

    @Test
    fun theKeyboardNeverStaysOnTheMinusOfThePlayingSong() {
        showForKeyboard()
        minus("Moth Lantern").performClick()
        compose.onNodeWithText(text(R.string.modal_done)).assertIsFocused()
    }

    @Test
    fun theKeyboardGoesToTheOnlySongThatUndoBringsBack() {
        showForKeyboard(queueState(listOf("Moth Lantern"), playing = 0))
        minus("Moth Lantern").performClick()
        compose.onNodeWithText(text(R.string.player_queue_empty_title)).assertIsDisplayed()
        compose.onNodeWithText(text(R.string.modal_undo)).performClick()
        compose.onNode(isFocused() and hasText("Moth Lantern")).assertExists()
    }

    @Test
    fun theKeyboardStaysWithASongThatLeavesEndless() {
        showForKeyboard()
        val handle = compose.onNodeWithContentDescription(text(R.string.player_move_song, "Driftwood"))
        handle.performClick()
        compose.onNodeWithText(text(R.string.player_add_to_up_next)).performClick()
        handle.assertIsFocused()
    }

    @Test
    fun aSongThatReturnsOutOfSightLeavesTheKeyboardAtDone() {
        val songs = listOf("Opener", "Moth Lantern", "Cold Frame") + (1..40).map { "Song $it" }
        showForKeyboard(queueState(songs, playing = 1))
        minus("Cold Frame").performClick()
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Song 40"))
        compose.onNodeWithText(text(R.string.modal_undo)).performClick()
        compose.onNodeWithText(text(R.string.modal_done)).assertIsFocused()
    }

    @Test
    fun aFingerLeavesTheFocusWhereItIs() {
        showForKeyboard(mode = InputMode.Touch)
        minus("Cold Frame").performClick()
        compose.onAllNodes(isFocused()).assertCountEquals(0)
    }

    @Test
    fun aMinusRestsForAMomentWhenAnotherSongStarts() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        compose.runOnIdle { state = queueState(whole.queueTracks.map { it.title }, playing = 2, endless = setOf("Driftwood")) }
        minus("Wisteria").performClick()
        minus("Cold Frame").performClick()
        assertTrue("$asked", asked.isEmpty())
        // The dialog names its song and has not moved.
        compose.onNodeWithContentDescription(text(R.string.player_move_song, "Greenhouse Radio")).performClick()
        compose.onNodeWithText(text(R.string.player_remove_from_queue)).performClick()
        assertEquals(listOf("remove 4"), asked)
        ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        minus("Wisteria").performClick()
        assertEquals("remove 3", asked.last())
    }

    @Test
    fun theSwitchOfEndlessTakesNoPressRightAfterAMinus() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        val switch = compose.onNodeWithContentDescription(text(R.string.player_endless_toggle_aria))
        minus("Greenhouse Radio").performClick()
        switch.performClick()
        assertEquals(listOf("remove 4"), asked)
        ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        switch.performClick()
        assertEquals(2, asked.size)
    }

    @Test
    fun whatTheDialogLayOverTakesNoPressRightAfterItHasClosed() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        fun close(title: String, word: Int) {
            compose.onNodeWithContentDescription(text(R.string.player_move_song, title)).performClick()
            compose.onNodeWithText(text(word)).performClick()
            val asked = asked.toList()
            compose.onNodeWithText("Wisteria").performClick()
            minus("Cold Frame").performClick()
            compose.onNodeWithContentDescription(text(R.string.player_endless_toggle_aria)).performClick()
            assertEquals(asked, this.asked)
            ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        }
        close("Greenhouse Radio", R.string.player_remove_from_queue)
        close("Driftwood", R.string.player_add_to_up_next)
        assertEquals(listOf("remove 4", "promote 5"), asked)
        compose.onNodeWithText("Wisteria").performClick()
        assertEquals("play 3", asked.last())
    }

    @Test
    fun aScreenReaderHearsWhichSongPlays() {
        show()
        compose.onNode(hasStateDescription(text(R.string.player_now_playing))).assert(hasText("Moth Lantern"))
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aLongReasonIsReadInFull() {
        RuntimeEnvironment.setFontScale(2f)
        val reason = "Because you played Greenhouse Radio by Hollow Pines"
        show(queueState(listOf("Moth Lantern", "Driftwood"), playing = 0, endless = setOf("Driftwood")).let { queue ->
            val metas = queue.playback.queueTrackMetas.map { it.copy(reasonLabel = reason.takeIf { _ -> it.isEndless }) }
            queue.copy(playback = queue.playback.copy(queueTrackMetas = metas))
        })
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(reason))
        val lines = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(reason, useUnmergedTree = true).fetchSemanticsNode()
            .config[SemanticsActions.GetTextLayoutResult].action?.invoke(lines)
        assertTrue("wraps", lines.single().lineCount > 1)
        assertFalse("cut", lines.single().hasVisualOverflow)
        save("queue-reason-large")
    }

    private fun notice(message: UndoMessage) = UndoNotice("queue:1", message, SystemClock.elapsedRealtime() + 4_000)

    @Test
    fun removingAndClearingLeaveTheSheetAsHighAsItWas() {
        show()
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        val top = titleTop("Moth Lantern")
        compose.onNodeWithText(text(R.string.player_clear_up_next)).performClick()
        assertEquals(listOf("clear"), asked)
        compose.mainClock.autoAdvance = false
        fun shows(queue: AppUiState, message: UndoMessage, picture: String) {
            compose.runOnIdle { state = queue.copy(undoNotice = notice(message)) }
            compose.waitForIdle()
            compose.mainClock.advanceTimeBy(500)
            assertEquals(top, titleTop("Moth Lantern"))
            save(picture)
        }
        val left = listOf("Opener", "Moth Lantern", "Cold Frame", "Greenhouse Radio", "Driftwood")
        shows(queueState(left, 1, setOf("Driftwood")), UndoMessage.Text(R.string.player_removed_song, "Wisteria"), "queue-removed")
        shows(queueState(left.take(2), 1), UndoMessage.Count(R.plurals.player_cleared_songs, 4), "queue-cleared")
        compose.onNodeWithText(text(R.string.player_clear_up_next)).assertIsNotEnabled()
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
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theLastSongIsNotUnderANoticeWithLargeLettersEither() {
        RuntimeEnvironment.setFontScale(2f)
        val many = listOf("Moth Lantern") + (2..40).map { "Song $it" }
        val dropped = UndoMessage.Text(R.string.undo_deleting, "The Rain Over The Old Greenhouse")
        show(queueState(many, playing = 0).copy(undoNotice = notice(dropped)))
        val list = compose.onNode(hasScrollToIndexAction())
        list.performScrollToNode(hasContentDescription(text(R.string.player_endless_toggle_aria)))
        // From above the notice.
        list.performTouchInput { down(topCenter + Offset(0f, 60f)); repeat(4) { moveBy(Offset(0f, -400f)) }; up() }
        val endless = compose.onNodeWithContentDescription(text(R.string.player_endless_toggle_aria)).getUnclippedBoundsInRoot()
        val message = compose.onNodeWithContentDescription(text(R.string.undo_deleting, "The Rain Over The Old Greenhouse"))
            .getUnclippedBoundsInRoot()
        assertTrue("$message needs more than two lines", message.height > 100.dp)
        assertTrue("$endless above $message", endless.bottom < message.top)
        save("queue-notice-large-de")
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
        val songs = whole.queueTracks.map { it.id }
        show(whole.copy(saveQueue = SaveQueueUi(songs)))
        save("queue-save")
        fun button(word: Int) = compose.onNodeWithText(text(word)).getUnclippedBoundsInRoot()
        val cancelAtRest = button(R.string.modal_cancel)
        val saveAtRest = button(R.string.settings_save)
        compose.onNodeWithContentDescription(text(R.string.playlists_name_label)).performTextReplacement("Evening")
        compose.onNodeWithText(text(R.string.settings_save)).performClick()
        assertEquals(listOf("save as Evening"), asked)
        compose.runOnIdle { state = state.copy(saveQueue = state.saveQueue?.copy(saving = true)) }
        // The button stays as it is and sends nothing twice.
        compose.onNodeWithText(text(R.string.modal_saving)).assertIsEnabled().performClick()
        assertEquals(listOf("save as Evening"), asked)
        compose.runOnIdle { state = state.copy(saveQueue = SaveQueueUi(songs, error = R.string.errors_server_unreachable)) }
        val message = compose.onNodeWithText(text(R.string.errors_server_unreachable)).assertIsDisplayed()
        // Retry is another word, so only its left edge may differ.
        assertEquals("nothing moves", cancelAtRest, button(R.string.modal_cancel))
        assertEquals("nothing moves", saveAtRest.copy(left = 0.dp), button(R.string.modal_retry).copy(left = 0.dp))
        val title = compose.onAllNodesWithText(text(R.string.playlists_save_playlist_btn)).onLast().getUnclippedBoundsInRoot()
        val field = compose.onNodeWithContentDescription(text(R.string.playlists_name_label)).getUnclippedBoundsInRoot()
        val cancel = compose.onNodeWithText(text(R.string.modal_cancel), useUnmergedTree = true).getUnclippedBoundsInRoot()
        for (left in listOf(field, message.getUnclippedBoundsInRoot(), cancel)) assertEdge("starts", title.left, left.left)
        val retry = compose.onNodeWithText(text(R.string.modal_retry), useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEdge("ends", field.right, retry.right)
        save("queue-save-failed")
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
        save("queue-320")
        assertToolbarFits(saveInWords = true)
        save("queue-edit-320")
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

    private fun assertOneWholeLine(word: Int) {
        val lines = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(text(word), useUnmergedTree = true)
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(lines) }
        val shown = lines.single()
        assertEquals(text(word), 1, shown.lineCount)
        assertTrue(text(word), shown.getLineRight(0) <= shown.size.width + 0.5f)
    }

    /** The buttons keep their words, the count goes below Edit and Done. */
    private fun assertLargeLettersFit(language: String) {
        RuntimeEnvironment.setFontScale(2f)
        show()
        fun word(id: Int) = compose.onNodeWithText(text(id), useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        val edit = compose.onNodeWithText(text(R.string.modal_edit)).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertOneWholeLine(R.string.modal_edit)
        assertEdge("Edit ends", width - 16.dp, edit.right)
        save("queue-large-$language")
        compose.onNodeWithText(text(R.string.modal_edit)).performClick()
        val done = compose.onNodeWithText(text(R.string.modal_done)).getUnclippedBoundsInRoot()
        assertOneWholeLine(R.string.modal_done)
        assertEdge("Done ends", width - 16.dp, done.right)
        val clear = word(R.string.player_clear_up_next)
        assertOneWholeLine(R.string.player_clear_up_next)
        assertTrue("$clear before or below $done", clear.right <= done.left || clear.top >= done.bottom)
        val count = RuntimeEnvironment.getApplication().resources.getQuantityString(R.plurals.player_song_count, 6, 6)
        val counted = compose.onNode(hasText(count) or hasContentDescription(count)).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("$counted below $done", counted.top >= done.bottom)
        if (clear.top >= done.bottom) {
            assertEdge("Clear ends", width - 16.dp, clear.right)
            assertTrue("$counted before $clear", counted.right <= clear.left)
        }
        save("queue-edit-large-$language")

        // What saves the queue ends where the field ends, on whatever line it is.
        compose.runOnIdle { state = state.copy(saveQueue = SaveQueueUi(listOf("1", "2"))) }
        fun end() = compose.onNodeWithContentDescription(text(R.string.playlists_name_label)).getUnclippedBoundsInRoot().right
        assertEdge("Save ends", end(), word(R.string.settings_save).right)
        compose.runOnIdle { state = state.copy(saveQueue = SaveQueueUi(listOf("1", "2"), error = R.string.errors_server_unreachable)) }
        assertEdge("Retry ends", end(), word(R.string.modal_retry).right)
        save("queue-save-large-$language")
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun largeLettersFitInEnglish() = assertLargeLettersFit("en")

    @Test
    @Config(qualifiers = "fr-w320dp-h640dp-xhdpi")
    fun largeLettersFitInFrench() = assertLargeLettersFit("fr")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun largeLettersFitInGerman() = assertLargeLettersFit("de")

    @Test
    @Config(qualifiers = "es-w320dp-h640dp-xhdpi")
    fun largeLettersFitInSpanish() = assertLargeLettersFit("es")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun largeLettersFitInRussian() = assertLargeLettersFit("ru")

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theSongsStayWhereTheyAreBetweenEditAndDone() {
        var look by mutableStateOf("en" to 1f)
        lateinit var context: Context
        compose.setContent {
            val base = LocalContext.current
            context = remember(look) {
                val (language, letters) = look
                base.createConfigurationContext(
                    Configuration(base.resources.configuration).apply {
                        setLocale(Locale(language))
                        fontScale = letters
                    },
                )
            }
            CompositionLocalProvider(
                LocalContext provides context,
                LocalConfiguration provides context.resources.configuration,
                LocalDensity provides Density(context),
            ) {
                key(look) { SoulbeetTheme { QueueContent(whole, "test.art", actions) } }
            }
        }
        val moved = mutableListOf<String>()
        for (language in listOf("en", "fr", "de", "es", "ru")) {
            for (letters in listOf(1f, 1.3f, 1.5f, 1.8f, 2f)) {
                compose.runOnIdle { look = language to letters }
                compose.waitForIdle()
                val before = titleTop("Moth Lantern")
                compose.onNodeWithText(context.getString(R.string.modal_edit)).performClick()
                compose.onNodeWithText(context.getString(R.string.modal_done)).assertIsDisplayed()
                val shift = titleTop("Moth Lantern") - before
                if (abs(shift.value) > 0.1f) moved += "$language $letters by $shift"
            }
        }
        assertEquals(emptyList<String>(), moved)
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
