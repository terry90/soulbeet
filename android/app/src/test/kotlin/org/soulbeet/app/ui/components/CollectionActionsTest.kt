package org.soulbeet.app.ui.components

import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.R
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.media.PinDownloadPhase

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w412dp-h915dp-xhdpi")
class CollectionActionsTest {
    @get:Rule val compose = createComposeRule()

    private val done = mutableListOf<String>()
    private val enabled = mutableStateOf(true)
    private val room = mutableStateOf(380.dp)

    private fun show() = compose.setContent {
        SoulbeetTheme {
            Box(Modifier.width(room.value)) {
                CollectionActions(
                    enabled = enabled.value,
                    onPlay = { done += "play" },
                    onShuffle = { done += "shuffle" },
                    modifier = Modifier.testTag("row"),
                    offline = { OfflineCircle(kept = false, progress = null, enabled = true, onToggle = {}, onRest = {}) },
                    dots = {
                        DotsMenu(label = "dots", title = "Night Garden", circle = true) {
                            MenuEntry(Icons.Outlined.Edit, "Edit", {})
                        }
                    },
                )
            }
        }
    }

    private fun word(id: Int) = RuntimeEnvironment.getApplication().getString(id)

    private fun button(name: String) =
        compose.onNode(hasClickAction() and (hasText(name) or hasContentDescription(name)))

    /** The words of all buttons stay whole, 8 dp apart, 48 high, on one line inside the page. */
    private fun assertOneLine(shuffleInWords: Boolean) {
        val shuffle = word(R.string.android_common_shuffle)
        val bounds = listOf(word(R.string.android_common_play), shuffle, word(R.string.library_offline_keep), "dots")
            .map { button(it).getUnclippedBoundsInRoot() }
        for ((left, right) in bounds.zipWithNext()) {
            assertEquals(8f, (right.left - left.right).value, 0.6f)
            assertEquals(left.top, right.top)
        }
        for (button in bounds) assertEquals(48f, button.height.value, 0.1f)
        assertEquals("the row starts with the title", 0.dp, bounds.first().left)
        assertTrue("the row ends inside the page", bounds.last().right <= room.value)
        assertEquals(shuffleInWords, bounds[1].width > 48.dp)
        assertEquals(shuffleInWords, compose.onAllNodes(hasText(shuffle)).fetchSemanticsNodes().isNotEmpty())
    }

    @Test
    fun thereIsRoomForTheWordsOnAPhone() {
        show()
        assertOneLine(shuffleInWords = true)
        room.value = 328.dp
        assertOneLine(shuffleInWords = true)
        button("Shuffle").performClick()
        button("Play").performClick()
        compose.runOnIdle { assertEquals(listOf("shuffle", "play"), done) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "ru-w360dp-h800dp-xhdpi")
    fun shuffleGivesUpItsWordWhereRussianHasNoRoom() {
        room.value = 328.dp
        show()
        assertOneLine(shuffleInWords = false)
        button(word(R.string.android_common_shuffle)).performClick()
        compose.runOnIdle { assertEquals(listOf("shuffle"), done) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w360dp-h800dp-xhdpi")
    fun germanKeepsOneLineOnTheSmallestPhone() {
        room.value = 288.dp
        show()
        assertOneLine(shuffleInWords = false)
    }

    @Test
    @Config(sdk = [34], qualifiers = "es-w360dp-h800dp-xhdpi")
    fun thePlayWordStaysWholeWhereSpanishHasTheLeastRoom() {
        room.value = 288.dp
        show()
        assertOneLine(shuffleInWords = false)
    }

    @Test
    fun largeTextKeepsOneLine() {
        RuntimeEnvironment.setFontScale(1.5f)
        room.value = 328.dp
        show()
        assertOneLine(shuffleInWords = false)
    }

    private fun assertThePlayWordIsWholeWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        room.value = 288.dp
        show()
        assertOneLine(shuffleInWords = false)
        // Whole, or the icon alone with the word for a screen reader. Never smaller.
        val play = word(R.string.android_common_play)
        val words = compose.onAllNodesWithText(play, useUnmergedTree = true).fetchSemanticsNodes()
        if (words.isEmpty()) {
            compose.onNodeWithContentDescription(play).assertExists()
        } else {
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(play, useUnmergedTree = true)
                .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            assertTrue(!layouts.single().isLineEllipsized(0))
            assertEquals(15f, layouts.single().layoutInput.style.fontSize.value)
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theLargestTextDoesNotCutTheGermanPlayWord() = assertThePlayWordIsWholeWithTheLargestText()

    @Test
    @Config(sdk = [34], qualifiers = "es-w320dp-h640dp-xhdpi")
    fun theLargestTextDoesNotCutTheSpanishPlayWord() = assertThePlayWordIsWholeWithTheLargestText()

    @Test
    fun theRowStandsBeforeThereIsAnythingToPlay() {
        enabled.value = false
        show()
        assertOneLine(shuffleInWords = true)
        button("Play").assertIsNotEnabled()
        button("Shuffle").assertIsNotEnabled()
    }

    @Test
    fun aRowAndThePageItOpensSayTheSameAboutTheOfflineCopy() {
        val target = "Night Garden"
        val songs = List(3) { buildFallbackFfiTrack("s$it", "Song $it", "Hollow Pines", target, null, 200uL) }
        val state = mutableStateOf<Triple<Int, PinDownloadProgress?, Int>>(Triple(3, null, 3))
        compose.setContent {
            val (total, work, here) = state.value
            SoulbeetTheme {
                Column {
                    OfflineDownloadIconButton(true, offlineProgress(work, true, total), {}, target)
                    val saved = songs.take(here).map { it.id }.toSet()
                    OfflineCircle(true, offlineProgress(work, true, songs.take(total), saved), true, {}, {})
                }
            }
        }
        fun says(total: Int, work: PinDownloadPhase?, here: Int, row: String, page: String) {
            compose.runOnIdle { state.value = Triple(total, work?.let { PinDownloadProgress(0, 1, it) }, here) }
            compose.onNodeWithContentDescription(row).assertExists()
            compose.onNodeWithContentDescription(page).assertExists()
        }
        fun rowSays(id: Int) = RuntimeEnvironment.getApplication().getString(id, target)
        says(3, null, 3, rowSays(R.string.android_comp_remove_dl_target_cd), "Remove offline copy")
        says(3, PinDownloadPhase.INCOMPLETE, 2, rowSays(R.string.android_comp_rest_dl_cd), "Download the rest (2 of 3)")
        says(3, PinDownloadPhase.QUEUED, 2, rowSays(R.string.android_comp_cancel_queued_dl_cd), "Stop download (waiting)")
        says(0, null, 0, rowSays(R.string.android_comp_cancel_queued_dl_cd), "Stop download (waiting)")
    }

    @Test
    fun theOfflineCircleSaysWhatAPressDoesAndNeverChangesItsSize() {
        val kept = mutableStateOf(false)
        val progress = mutableStateOf<PinDownloadProgress?>(null)
        compose.setContent {
            SoulbeetTheme {
                OfflineCircle(kept.value, progress.value, true, { done += "toggle" }, { done += "rest" })
            }
        }
        fun press(name: String, does: String) {
            val circle = compose.onNodeWithContentDescription(name)
            val bounds = circle.getUnclippedBoundsInRoot()
            assertEquals(name, 48.dp to 48.dp, bounds.width to bounds.height)
            circle.performClick()
            compose.runOnIdle { assertEquals(name, does, done.last()) }
        }
        press("Keep offline", "toggle")
        kept.value = true
        progress.value = PinDownloadProgress(0, 12, PinDownloadPhase.QUEUED)
        press(word(R.string.library_offline_waiting), "toggle")
        progress.value = PinDownloadProgress(3, 12, PinDownloadPhase.DOWNLOADING)
        press(RuntimeEnvironment.getApplication().getString(R.string.library_offline_loading, "3", "12"), "toggle")
        progress.value = PinDownloadProgress(3, 12, PinDownloadPhase.INCOMPLETE)
        press(RuntimeEnvironment.getApplication().getString(R.string.library_offline_incomplete, "3", "12"), "rest")
        progress.value = null
        press(word(R.string.library_offline_remove), "toggle")
    }
}
