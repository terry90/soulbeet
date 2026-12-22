package org.soulbeet.app.ui

import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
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
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.albumDownloadKey
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.RemoteAlbumDetailSheet
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineTrackMatch

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class AlbumDownloadButtonsTest {
    @get:Rule val compose = createComposeRule()

    private val asked = mutableListOf<String>()
    private val states = mutableStateOf<AlbumDownloadState?>(null)
    private val album = FfiOnlineAlbumMatch(
        id = "driftwood", title = "Driftwood Codes", artist = "Static Harbor", artistId = null,
        releaseDate = "2019-05-10", coverUrl = null, mbid = null, releaseTypes = listOf("Album"),
        trackCount = 3u, provider = "musicbrainz",
    )
    private val tracks = listOf("Tidal Memory", "Rust and Salt", "Lighthouse Arithmetic").map { title ->
        FfiOnlineTrackMatch(
            id = title, mbid = title, releaseMbid = null, title = title, artist = "Static Harbor", artistId = null,
            album = "Driftwood Codes", albumId = "driftwood", durationSecs = 214u, year = 2019u, coverUrl = null,
            variantLabel = null, provider = "musicbrainz",
        )
    }

    private fun show() {
        compose.setContent {
            SoulbeetTheme {
                RemoteAlbumDetailSheet(
                    detail = RemoteAlbumDetailUi(album = album, tracks = tracks, isLoading = false),
                    state = AppUiState(
                        albumDownloadStates = states.value?.let { mapOf(albumDownloadKey(album) to it) }.orEmpty(),
                    ),
                    onDismiss = {},
                    onBackToArtist = null,
                    onOpenArtist = {},
                    onDownloadAlbum = { asked += "album" },
                    onDownloadOptions = { asked += "options" },
                    onAcquireTrack = {},
                )
            }
        }
        compose.focusSheet()
    }

    private fun button(text: String) = compose.onNode(hasText(text) and hasClickAction())

    @Test
    fun anAlbumOffersEverySourceBesideTheAutomaticDownload() {
        show()
        compose.saveScreen("album")
        val album = button("Download Album").assertHeightIsAtLeast(48.dp).getUnclippedBoundsInRoot()
        val options = button("Download options").assertHeightIsAtLeast(48.dp).getUnclippedBoundsInRoot()
        assertEquals(album.top, options.top)
        assertEquals(8f, (options.left - album.right).value, 0.6f)
        button("Download Album").performClick()
        button("Download options").performClick()
        assertEquals(listOf("album", "options"), asked)
    }

    @Test
    fun songsThatNeedAChoiceLeaveOneButton() {
        states.value = AlbumDownloadState.NeedsManualChoice(
            batchId = "b", searchId = "s", candidates = emptyList(), reason = FfiManualReason.NoConfidentMatch,
            albumTitle = album.title, artist = album.artist, albumId = album.id,
        )
        show()
        compose.saveScreen("album-choose")
        button("Download options").assertIsDisplayed().performClick()
        assertEquals(listOf("album"), asked)
        compose.onNodeWithText("Download Album").assertDoesNotExist()
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun longWordsStandBelowEachOther() {
        show()
        compose.saveScreen("album-de-320")
        val album = button("Album herunterladen").getUnclippedBoundsInRoot()
        val options = button("Download-Optionen").getUnclippedBoundsInRoot()
        assertEquals(album.left, options.left)
        assertEquals(8f, (options.top - album.bottom).value, 0.6f)
    }
}
