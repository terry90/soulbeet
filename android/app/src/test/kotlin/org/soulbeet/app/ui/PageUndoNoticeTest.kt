package org.soulbeet.app.ui

import android.os.SystemClock
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.PageNotices
import org.soulbeet.app.ui.components.PageUndoNotice
import org.soulbeet.app.ui.screens.NewPicks
import org.soulbeet.core.FfiDiscoveryTrack

/** Undo of a page beside the card with the new songs. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class PageUndoNoticeTest {
    @get:Rule val compose = createComposeRule()

    private val notice = mutableStateOf<UndoNotice?>(null)
    private val picks = mutableStateOf(listOf(pick("a"), pick("b")))
    private val page = PaddingValues(top = 64.dp, bottom = 140.dp)

    private fun pick(id: String) = TriageCardItem(
        discovery = FfiDiscoveryTrack(
            id = "pick-$id",
            songId = "song-$id",
            artist = "Static Harbor",
            title = "Song $id",
            album = null,
            folderPath = null,
            profileSlug = "fresh_picks",
            mixSlug = null,
            status = "pending",
            createdAt = null,
            expiresAt = null,
            reasonJson = null,
            excludeFromCoreTaste = false,
            updatedAt = 1_700_000_000L,
        ),
        track = null,
        isOfflineCached = false,
    )

    private val discover = mutableStateOf(true)
    private val scroll = ScrollState(0)

    private fun show() {
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxSize()) {
                    if (discover.value) Box(Modifier.verticalScroll(scroll).padding(page).padding(horizontal = 16.dp)) {
                        NewPicks(
                            state = AppUiState(isBooting = false, hasLoadedLibrarySnapshot = true, triageDeck = picks.value),
                            mixes = emptyList(),
                            artAuthority = "test.art",
                            onPreview = {},
                            modifier = Modifier.padding(bottom = 400.dp),
                        )
                    }
                    PageUndoNotice(notice.value, onUndo = {}, page = page, of = discover.value)
                }
            }
        }
    }

    private fun drop(key: String) {
        val end = SystemClock.elapsedRealtime() + 4_000
        compose.runOnIdle { notice.value = UndoNotice(key, UndoMessage.Text(R.string.undo_dropped, "Song $key"), end) }
        compose.waitForIdle()
    }

    private fun undo() = compose.onNodeWithText("Undo").assertIsDisplayed().getUnclippedBoundsInRoot()
    private fun control() = compose.onNodeWithTag("Decision2").getUnclippedBoundsInRoot()

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h460dp-xhdpi")
    fun undoNeverLiesOnTheButtonsOfTheNextSong() {
        show()
        val before = control()
        drop("z")
        assertTrue("${undo()} over ${control()}", undo().bottom <= control().top)
        assertEquals("under the title bar", 68f, undo().top.value, 1f)
        assertEquals("nothing moves for it", before, control())

        // What scrolls under it later does not make it jump.
        compose.onNodeWithText("Song a").performScrollTo()
        assertEquals(68f, undo().top.value, 1f)
    }

    /** However far the page is scrolled, one of the two places leaves the buttons free, or hides less of them. */
    private fun undoLeavesTheButtonsFreeOnAScrolledPage(heightDp: Float) {
        show()
        var covered = 0
        for (step in 0..scroll.maxValue step with(compose.density) { 12.dp.roundToPx() }) {
            compose.runOnIdle { notice.value = null }
            compose.runOnIdle { runBlocking { scroll.scrollTo(step) } }
            drop("at-$step")
            val pill = control()
            val seen = maxOf(pill.top.value + 6f, 0f) to minOf(pill.bottom.value - 6f, heightDp)
            val height = undo().let { it.bottom.value - it.top.value }
            fun hidden(top: Float) = (minOf(top + height + 8f, seen.second) - maxOf(top - 8f, seen.first)).coerceAtLeast(0f)
            val places = listOf(68f, heightDp - 140f - 16f - height)
            val here = hidden(undo().top.value)
            assertTrue("scrolled $step: hides $here of $seen", here <= places.minOf(::hidden) + 8f)
            if (places.minOf(::hidden) == 0f) assertEquals("scrolled $step: 8 between ${undo()} and $seen", 0f, here, 0.6f) else covered++
        }
        assertTrue("seen beside and under it", scroll.maxValue > 0)
        println("PageUndoNotice $heightDp: no free place at $covered steps")
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w844dp-h330dp-land-xhdpi")
    fun undoLeavesTheButtonsFreeAt844By330() = undoLeavesTheButtonsFreeOnAScrolledPage(330f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w915dp-h350dp-land-xhdpi")
    fun undoLeavesTheButtonsFreeAt915By350() = undoLeavesTheButtonsFreeOnAScrolledPage(350f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w568dp-h320dp-land-xhdpi")
    fun undoLeavesTheButtonsFreeAt568By320() = undoLeavesTheButtonsFreeOnAScrolledPage(320f)

    /** A song dropped on another page, and Discover opened within the five seconds. */
    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h460dp-xhdpi")
    fun undoLooksForItsPlaceAgainOnTheNextPage() {
        discover.value = false
        show()
        drop("z")
        val low = (460 - 140 - 16).toFloat()
        assertEquals("nothing to keep free", low, undo().bottom.value, 1f)
        compose.runOnIdle { discover.value = true }
        compose.waitForIdle()
        assertTrue("${undo()} over ${control()}", undo().bottom <= control().top)
        assertEquals(68f, undo().top.value, 1f)
        compose.runOnIdle { discover.value = false }
        compose.waitForIdle()
        assertEquals(low, undo().bottom.value, 1f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
    fun undoStandsAboveTheLowestBarWhereThereIsRoom() {
        show()
        drop("z")
        assertEquals((844 - 140 - 16).toFloat(), undo().bottom.value, 1f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h460dp-xhdpi")
    fun undoStandsLowWhenNoSongIsLeft() {
        show()
        compose.runOnIdle { picks.value = emptyList() }
        compose.waitForIdle()
        drop("z")
        assertEquals((460 - 140 - 16).toFloat(), undo().bottom.value, 1f)
    }

    /** What is said about a download comes and goes while something can still be undone. */
    @Test
    @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
    fun aMessageStandsAboveUndoAndNeverMovesIt() {
        val message = mutableStateOf(true)
        compose.setContent {
            SoulbeetTheme {
                PageNotices(notice.value, onUndo = {}, page = page, of = Unit) {
                    if (message.value) Text("On its way", Modifier.height(40.dp))
                }
            }
        }
        val low = (844 - 140 - 16).toFloat()
        fun words() = compose.onNodeWithText("On its way").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertEquals(low, words().bottom.value, 1f)
        drop("z")
        assertEquals(low, undo().bottom.value, 1f)
        assertTrue("${words()} ${undo()}", words().bottom <= undo().top - 8.dp)
        compose.runOnIdle { message.value = false }
        assertEquals(low, undo().bottom.value, 1f)
        compose.runOnIdle { message.value = true }
        assertTrue("${words()} ${undo()}", words().bottom <= undo().top - 8.dp)
    }
}
