package org.soulbeet.app.ui.components

import android.os.SystemClock
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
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
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.R
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.data.UndoHost
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.focusSheet
import org.soulbeet.app.ui.saveScreen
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

    /** Its words are as far from both edges. */
    private fun assertUndo(isBelow: Boolean) {
        val undoWord = RuntimeEnvironment.getApplication().getString(R.string.modal_undo)
        val card = compose.onNodeWithTag("under").getUnclippedBoundsInRoot()
        val message = compose.onNodeWithText("Cold", substring = true, useUnmergedTree = true).getUnclippedBoundsInRoot()
        val undo = compose.onNodeWithText(undoWord, useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals((message.left - card.left).value, (card.right - undo.right).value, 0.6f)
        if (isBelow) assertTrue("$undo below $message", undo.top >= message.bottom)
        else assertTrue("$undo beside $message", undo.left >= message.right && undo.top < message.bottom)
    }

    @Test
    fun undoIsBesideTheWords() {
        show(notice("Cold Frame"))
        assertUndo(isBelow = false)
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun undoGoesBelowTheWordsWhenLargeLettersLeaveThemNoRoom() {
        RuntimeEnvironment.setFontScale(2f)
        show(notice("Cold Frame"))
        assertUndo(isBelow = true)
    }

    @Test
    fun onlyTheNameOfTheSongIsShortened() {
        // A line of ten letters.
        fun lines(before: String, after: String) = { name: String -> (before.length + name.length + after.length + 9) / 10 }
        assertEquals("Cold Frame", fittingName("Cold Frame", lines("", " deleted")))
        assertEquals("two lines", "Rain Over T\u2026", fittingName("Rain Over The Old Greenhouse", lines("", " deleted")))
        assertEquals("the lines that the other words need", "Rain Over The\u2026", fittingName("Rain Over The Old Greenhouse", lines("", " is being deleted from it")))
        assertEquals("half of a sign is none", "1234567\u2026", fittingName("1234567\uD83C\uDF3F and more", lines("", " is deleted.")))
    }

    private fun assertEndsWhole(message: Int, end: String) {
        val title = "A Very Long Song Name That Goes On And On, Remastered For The Second Time"
        shown = SystemClock.elapsedRealtime().let { UndoNotice("drop:1", UndoMessage.Text(message, title), it + 4_000, it) }
        compose.setContent { SoulbeetTheme { UndoNoticeBar(shown, onUndo = {}) } }
        val app = RuntimeEnvironment.getApplication()
        val whole = compose.onNodeWithContentDescription(app.getString(message, title)).assertIsDisplayed()
        val lines = mutableListOf<TextLayoutResult>()
        whole.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(lines) }
        val text = lines.single().layoutInput.text.text
        assertTrue(text, text.endsWith(end) && "\u2026" in text)
        assertFalse("cut", lines.single().didOverflowHeight)
    }

    @Test
    fun aLongNameLeavesTheWordThatSaysWhatHappened() = assertEndsWhole(R.string.undo_not_deleted, "wasn’t deleted")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun withLargeLettersToo() {
        RuntimeEnvironment.setFontScale(2f)
        assertEndsWhole(R.string.undo_deleting, "aus der Mediathek gelöscht")
    }

    private val album = ContainerDetailUi(
        id = "night-garden", kind = ContainerKind.ALBUM, title = "Night Garden", subtitle = "Hollow Pines",
        comment = null, coverArtId = null, pinTarget = null, isPinned = false,
        tracks = List(3) { buildFallbackFfiTrack("$it", "Song $it", "Hollow Pines", "Night Garden", null, 252000uL) },
    )

    @Test
    fun thePageStaysBelowASheetThatIsDrawnFirst() {
        var page by mutableStateOf(false)
        compose.setContent {
            SoulbeetTheme {
                if (page) UndoNoticeBar(notice("Cold Frame"), onUndo = { pressed += "page" })
                Dialog(onDismissRequest = {}) { UndoNoticeBar(notice("Cold Frame"), onUndo = { pressed += "sheet" }) }
            }
        }
        compose.runOnIdle { page = true }
        compose.onNodeWithText("Undo").performClick()
        assertEquals(listOf("sheet"), pressed)
    }

    private fun showSheet(detail: () -> ContainerDetailUi, notice: () -> UndoNotice?) = compose.setContent {
        SoulbeetTheme {
            key(detail().id) {
                ContainerDetailSheet(
                    detail = detail(), state = AppUiState(selectedContainer = detail(), undoNotice = notice()),
                    artAuthority = "test.art", onDismiss = {}, onPlayAll = {},
                    onPlayIndex = {}, onTogglePin = {}, onStarTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
                    onShareAlbum = {}, onRemoveFromPlaylist = {}, onRemoveFromLibrary = {},
                    onRenamePlaylist = { _, _ -> }, onDeletePlaylist = { false }, onUndo = { pressed += it },
                )
            }
        }
    }

    @Test
    fun aSongDroppedFromAnAlbumCanBeTakenBackThere() {
        val dropped = notice("Song 1")
        showSheet({ album }, { dropped })
        compose.onNodeWithText("Undo").assertIsDisplayed().performClick()
        assertEquals(listOf("drop:Song 1"), pressed)
    }

    @Test
    fun aShortSheetStaysWhereItIsWhenANoticeComes() {
        var detail by mutableStateOf(album)
        showSheet({ detail }, { shown })
        val moved = mutableListOf<String>()
        for (kind in ContainerKind.entries) {
            compose.runOnIdle {
                shown = null
                detail = album.copy(id = kind.name, kind = kind)
            }
            compose.focusSheet()
            val before = compose.onNodeWithText("Song 1").getUnclippedBoundsInRoot().top
            compose.runOnIdle {
                val deleting = UndoMessage.Text(R.string.undo_deleting, "Song 3")
                shown = UndoNotice("removal:9", deleting, SystemClock.elapsedRealtime() + 4_000)
            }
            compose.onNodeWithText("Undo").assertIsDisplayed()
            val after = compose.onNodeWithText("Song 1").getUnclippedBoundsInRoot().top
            if (before != after) moved += "$kind from $before to $after"
            if (kind == ContainerKind.ALBUM) compose.saveScreen("album-short-notice")
        }
        assertEquals(emptyList<String>(), moved)
    }
}
