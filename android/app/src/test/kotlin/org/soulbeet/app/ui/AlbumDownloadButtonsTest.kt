package org.soulbeet.app.ui

import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AlbumDownloadState
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.albumDownloadKey
import org.soulbeet.app.albumStageLabels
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
    private val isDownloading = mutableStateOf(false)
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
                    detail = RemoteAlbumDetailUi(
                        album = album, tracks = tracks, isLoading = false, isDownloading = isDownloading.value,
                    ),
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

    /** Every step in a row. The two buttons stand as at rest, and all steps have words or all a sign. */
    private fun assertNothingMoves(areBeside: Boolean, showsSigns: Boolean) {
        fun word(id: Int, vararg of: Any) = RuntimeEnvironment.getApplication().getString(id, *of)
        fun runs(label: String, share: Int? = null, isOld: Boolean = false) = AlbumDownloadState.InFlight(
            stageLabel = label, lastUpdate = share.takeIf { isOld }, progress = share?.toDouble(),
            albumTitle = album.title, artist = album.artist, albumId = album.id,
        )
        val shares = listOf(5, 9, 10, 11, 41, 88, 99)
        val inLibrary = AlbumDownloadState.InLibrary(albumId = album.id)
        // What it says, the share it names, its state.
        val steps = buildList<Triple<String, Int?, AlbumDownloadState?>> {
            add(Triple(word(R.string.android_common_starting), null, null))
            for (label in albumStageLabels) if ("%" !in label) add(Triple(label, null, runs(label)))
            for (share in shares) add(Triple("Downloading $share%", share, runs("Downloading $share%", share)))
            for (share in shares) {
                val old = runs("Downloading $share%", share, isOld = true)
                add(Triple(word(R.string.downloads_last_update, "$share"), share, old))
            }
            add(Triple("Importing…", null, runs("Importing…", 99)))
            add(Triple(word(R.string.android_common_in_library), null, inLibrary))
        }
        show()
        val options = word(R.string.search_download_options)
        val first = compose.albumButton()
        fun buttons() = listOf(first, button(options)).map { it.getUnclippedBoundsInRoot() }
        fun places() = buttons() + (listOf(album.title) + tracks.map { it.title }).map {
            compose.onNodeWithText(it, useUnmergedTree = true).getUnclippedBoundsInRoot()
        }
        fun shown() = first.fetchSemanticsNode().config.getOrNull(SemanticsProperties.Text).orEmpty().joinToString("")
        fun spoken() = first.fetchSemanticsNode().config.getOrNull(SemanticsProperties.ContentDescription)
            ?.joinToString("") ?: shown()
        val rest = places()
        assertEquals(areBeside, rest[0].top == rest[1].top)
        assertEquals(word(R.string.android_search_download_album), shown())
        for ((words, share, state) in steps) {
            compose.runOnIdle {
                states.value = state
                isDownloading.value = state == null
            }
            compose.waitForIdle()
            assertEquals(words, rest, places())
            assertEquals(words, spoken())
            assertEquals(if (showsSigns) share?.let { "$it%" }.orEmpty() else words, shown())
        }
        // A failure adds its reason below, which makes the sheet taller. The buttons stay as they are to each other.
        compose.runOnIdle {
            states.value = AlbumDownloadState.Failed("Timed out waiting for a source. Try again.")
            isDownloading.value = false
        }
        compose.waitForIdle()
        fun List<DpRect>.apart() = listOf(this[1].left - this[0].left, this[1].top - this[0].top, this[0].width, this[0].height)
        assertEquals(rest.apart(), buttons().apart())
        val retry = word(R.string.android_search_retry_download)
        assertEquals(retry, spoken())
        assertEquals(if (showsSigns) "" else retry, shown())
        first.performClick()
        assertEquals(listOf("album"), asked)
    }

    @Test
    @Config(qualifiers = "en-w360dp-h800dp-xhdpi")
    fun nothingMovesOnASmallPhone() = assertNothingMoves(areBeside = false, showsSigns = false)

    @Test
    fun nothingMovesAt390() = assertNothingMoves(areBeside = true, showsSigns = true)

    @Test
    @Config(qualifiers = "en-w393dp-h852dp-xhdpi")
    fun nothingMovesAt393() = assertNothingMoves(areBeside = true, showsSigns = true)

    @Test
    @Config(qualifiers = "en-w412dp-h915dp-xhdpi")
    fun nothingMovesAt412() = assertNothingMoves(areBeside = true, showsSigns = true)

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun nothingMovesInGermanAt390() = assertNothingMoves(areBeside = false, showsSigns = false)

    @Test
    @Config(qualifiers = "de-w412dp-h915dp-xhdpi")
    fun nothingMovesInGermanAt412() = assertNothingMoves(areBeside = false, showsSigns = false)

    @Test
    @Config(qualifiers = "ru-w393dp-h852dp-xhdpi")
    fun nothingMovesInRussian() = assertNothingMoves(areBeside = false, showsSigns = false)

    @Test
    @Config(qualifiers = "es-w430dp-h932dp-xhdpi")
    fun nothingMovesInSpanish() = assertNothingMoves(areBeside = true, showsSigns = true)

    /** Tall, so that no song is out of view. */
    @Test
    @Config(qualifiers = "en-w320dp-h1400dp-xhdpi")
    fun nothingMovesWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        assertNothingMoves(areBeside = false, showsSigns = true)
    }
}
