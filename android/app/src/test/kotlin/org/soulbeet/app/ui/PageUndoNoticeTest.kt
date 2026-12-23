package org.soulbeet.app.ui

import android.os.SystemClock
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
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

    private fun show() {
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxSize()) {
                    Box(Modifier.verticalScroll(rememberScrollState()).padding(page).padding(horizontal = 16.dp)) {
                        NewPicks(
                            state = AppUiState(isBooting = false, hasLoadedLibrarySnapshot = true, triageDeck = picks.value),
                            mixes = emptyList(),
                            artAuthority = "test.art",
                            onPreview = {},
                            modifier = Modifier.padding(bottom = 400.dp),
                        )
                    }
                    PageUndoNotice(notice.value, onUndo = {}, page = page)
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
}
