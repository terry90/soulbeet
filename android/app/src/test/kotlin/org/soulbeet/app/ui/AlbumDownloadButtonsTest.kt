package org.soulbeet.app.ui

import android.view.WindowManager.LayoutParams
import android.view.inspector.WindowInspector
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AlbumDownloadState
import org.soulbeet.app.AppUiState
import org.soulbeet.app.PickNotice
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.albumDownloadKey
import org.soulbeet.app.allQueued
import org.soulbeet.app.catalogAlbum
import org.soulbeet.app.catalogSong
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.pickReason
import org.soulbeet.app.pickResult
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.transferList
import org.soulbeet.app.ui.components.PickNoticePopup
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.RemoteAlbumDetailSheet
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiPickHeading
import org.soulbeet.core.FfiPickWhy
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiTransferSnapshot

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class AlbumDownloadButtonsTest {
    @get:Rule val compose = createComposeRule()

    private val asked = mutableListOf<String>()
    private val states = mutableStateOf<AlbumDownloadState?>(null)
    private val album = catalogAlbum("Driftwood Codes")
    private val tracks = listOf("Tidal Memory", "Rust and Salt", "Lighthouse Arithmetic").map { catalogSong(it) }

    private val asking = AlbumDownloadState.InFlight(
        batchId = "b", albumTitle = album.title, artist = album.artist, albumId = album.id,
    )
    private val transfers = mutableStateOf<FfiTransferSnapshot?>(null)

    private fun show(notice: PickNotice? = null) {
        compose.setContent {
            SoulbeetTheme {
                RemoteAlbumDetailSheet(
                    detail = RemoteAlbumDetailUi(album = album, tracks = tracks, isLoading = false),
                    state = AppUiState(
                        folder = FolderCheck.READY,
                        albumDownloadStates = states.value?.let { mapOf(albumDownloadKey(album) to it) }.orEmpty(),
                        transferSnapshot = transfers.value,
                    ),
                    actions = CatalogActions(
                        pressAlbum = { asked += "press" },
                        getAlbum = { asked += "album" },
                        chooseAlbum = { asked += "sources" },
                        chooseEdition = { asked += "edition" },
                        pressSong = { asked += "press ${it.title}" },
                        openArtistNamed = { id, name, _ -> asked += "artist $id $name" },
                        viewTransfers = { asked += "transfers" },
                    ),
                    onDismiss = {},
                    onRetry = {},
                    onSettings = {},
                    pickNotice = { PickNoticePopup(notice, onViewTransfers = {}, onDismiss = {}) },
                )
            }
        }
        compose.focusSheet()
    }

    private fun button(name: String) = compose.onNodeWithContentDescription(name)

    private fun openMenu() = button("More options for Driftwood Codes").performClick()

    @Test
    fun theArrowDownloadsTheAlbumAndTheDotsOfferTheRest() {
        show()
        compose.saveScreen("album")
        compose.onNode(hasText("Static Harbor") and hasClickAction()).performClick()
        assertEquals(listOf("artist artist Static Harbor"), asked)
        asked.clear()
        val arrow = button("Download Driftwood Codes").assertHeightIsAtLeast(48.dp)
        arrow.performClick()
        arrow.performClick()
        assertEquals("a double tap is one press", listOf("press"), asked)
        asked.clear()
        openMenu()
        compose.onNodeWithText("Download only").performClick()
        openMenu()
        compose.onNodeWithText("Choose a source").performClick()
        openMenu()
        compose.onNodeWithText("Choose album edition").performClick()
        assertEquals(listOf("album", "sources", "edition"), asked)
    }

    @Test
    fun songsThatNeedAChoiceAskForItInTheSamePlace() {
        states.value = AlbumDownloadState.NeedsManualChoice(
            searchId = "s", candidates = emptyList(), reason = FfiManualReason.NoConfidentMatch, request = asking,
        )
        show()
        compose.saveScreen("album-choose")
        button("Choose a source for Driftwood Codes").performClick()
        assertEquals(listOf("press"), asked)
        compose.onNodeWithText("Choose a source").assertExists()
    }

    @Test
    fun theSongsComeWithTheirAlbumAndAreNotAskedForAgain() {
        states.value = asking
        transfers.value = transferList(requests = mapOf("b" to FfiStanding.Getting(42u)))
        show()
        compose.saveScreen("album-getting")
        compose.onNodeWithText("42%").assertExists()
        for (song in tracks) button("Downloading ${song.title}").assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), asked)
        openMenu()
        compose.onNodeWithText("View transfer").performClick()
        assertEquals(listOf("transfers"), asked)
    }

    @Test
    fun whyAnAlbumDidNotComeIsReadOnItsPageAndInItsMenu() {
        states.value = AlbumDownloadState.Failed("No matching files were found.", asking)
        show()
        compose.onNodeWithText("No matching files were found.").assertIsDisplayed()
        compose.saveScreen("album-failed")
        button("Retry Driftwood Codes").performClick()
        assertEquals(listOf("press"), asked)
        openMenu()
        compose.onAllNodesWithText("No matching files were found.").assertCountEquals(2)
        compose.onNodeWithText("View transfer").assertDoesNotExist()
    }

    @Test
    fun theAnswerStandsAtTheLowerEdgeOfTheAlbum() {
        states.value = asking
        show(PickNotice.Queued(allQueued))
        compose.saveScreen("album-queued")
        val message = compose.onNodeWithText("Queued \"Driftwood Codes\" (3 tracks) for download")
        message.assertExists()
        // Its window ends 16 above the end of the screen.
        val popup = WindowInspector.getGlobalWindowViews().last()
        val params = popup.layoutParams as LayoutParams
        assertEquals((844 - 16) * 2, params.y + popup.height)
    }

    @Test
    fun aSongThatWasRefusedIsNamedOnTheAlbum() {
        val gone = pickResult(FfiPickHeading.NEEDS_SOURCE, pickReason(FfiPickWhy.NotShared), queued = 2, otherSource = 1)
        show(PickNotice.Missing(gone.result))
        compose.saveScreen("album-not-queued")
        compose.onNodeWithText("2 queued, 1 needs a source").assertExists()
    }
}
