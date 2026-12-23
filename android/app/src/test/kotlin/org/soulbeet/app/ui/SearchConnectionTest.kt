package org.soulbeet.app.ui

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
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
import org.soulbeet.app.TrackAcquireState
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.albumDownloadKey
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.RemoteAlbumDetailSheet
import org.soulbeet.app.ui.screens.RemoteTrackRow
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineTrackMatch

/** A download in Search while the list of transfers is not up to date. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class SearchConnectionTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val lastUpdate = mutableStateOf<Int?>(null)
    private var closed = 0
    private val album = FfiOnlineAlbumMatch(
        id = "driftwood", title = "Driftwood Codes", artist = "Static Harbor", artistId = null,
        releaseDate = "2019-05-10", coverUrl = null, mbid = null, releaseTypes = listOf("Album"),
        trackCount = 3u, provider = "musicbrainz",
    )
    private val tracks = listOf("Lighthouse Arithmetic", "Tidal Memory").map { title ->
        FfiOnlineTrackMatch(
            id = title, mbid = title, releaseMbid = null, title = title, artist = "Static Harbor", artistId = null,
            album = "Driftwood Codes", albumId = "driftwood", durationSecs = 214u, year = 2019u, coverUrl = null,
            variantLabel = null, provider = "musicbrainz",
        )
    }
    private val song get() = TrackAcquireState.InFlight(
        stageLabel = "41%", lastUpdate = lastUpdate.value, artist = "Static Harbor", title = tracks[0].title,
    )

    private val named get() = RuntimeEnvironment.getApplication().getString(R.string.downloads_last_update, "41")
    private val runs = SemanticsMatcher("runs") {
        it.config.getOrElseNullable(SemanticsProperties.ProgressBarRangeInfo) { null } == ProgressBarRangeInfo.Indeterminate
    }

    private fun assertTheSongStays(name: String) {
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxWidth()) {
                    RemoteTrackRow(match = tracks[0], acquireState = song, onClick = {})
                }
            }
        }
        fun places() = listOf("Lighthouse Arithmetic", "Static Harbor · Driftwood Codes", "41%").map {
            compose.onNodeWithText(it, useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        } + compose.onNodeWithText("Lighthouse Arithmetic").getUnclippedBoundsInRoot()
        val live = places()
        compose.onNode(runs, useUnmergedTree = true).assertExists()

        compose.runOnIdle { lastUpdate.value = 41 }
        compose.waitForIdle()
        compose.saveScreen(name)
        assertEquals(live, places())
        compose.onNode(runs, useUnmergedTree = true).assertDoesNotExist()
        compose.onNodeWithContentDescription(named, useUnmergedTree = true).assertExists()

        compose.runOnIdle { lastUpdate.value = null }
        compose.waitForIdle()
        assertEquals(live, places())
        compose.onNodeWithContentDescription(named, useUnmergedTree = true).assertDoesNotExist()
    }

    @Test
    fun theSongAndItsShareStayWhereTheyAre() = assertTheSongStays("search-gone")

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theSongStaysOnANarrowPhone() = assertTheSongStays("search-gone-320")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun theSongStaysInGerman() = assertTheSongStays("search-gone-de")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theSongStaysInGermanOnANarrowPhone() = assertTheSongStays("search-gone-320-de")

    private val albumSheet: @Composable () -> Unit = {
        SoulbeetTheme {
            RemoteAlbumDetailSheet(
                detail = RemoteAlbumDetailUi(album = album, tracks = tracks, isLoading = false),
                state = AppUiState(
                    albumDownloadStates = mapOf(
                        albumDownloadKey(album) to AlbumDownloadState.InFlight(
                            stageLabel = "Downloading 41%", lastUpdate = lastUpdate.value, progress = 41.0,
                            albumTitle = album.title, artist = album.artist, albumId = album.id,
                        ),
                    ),
                    trackAcquireStates = mapOf(acquireTrackKey(tracks[0]) to song),
                ),
                onDismiss = { closed += 1 },
                onBackToArtist = null,
                onOpenArtist = {},
                onDownloadAlbum = {},
                onDownloadOptions = {},
                onAcquireTrack = {},
            )
        }
    }

    /** The button has room for its words or shows a sign instead. */
    private fun albumButton(said: String) =
        compose.albumButton().assert(hasText(said) or hasContentDescription(said))

    private fun assertTheAlbumStays(name: String) {
        compose.setContent(albumSheet)
        compose.focusSheet()
        // The last one is the song, the button of the album stands above it.
        fun places(said: String) = (tracks.map { it.title } + "41%").map {
            compose.onAllNodesWithText(it, useUnmergedTree = true).onLast().performScrollTo().getUnclippedBoundsInRoot()
        } + albumButton(said).getUnclippedBoundsInRoot()
        val live = places("Downloading 41%")
        compose.saveScreen(name.replace("gone", "live"))
        compose.runOnIdle { lastUpdate.value = 41 }
        compose.waitForIdle()
        compose.saveScreen(name)
        // The whole button, whatever it says.
        assertEquals(live, places(named))
        compose.onNode(runs, useUnmergedTree = true).assertDoesNotExist()
        compose.onAllNodesWithContentDescription(named, useUnmergedTree = true).onLast().assertExists()
    }

    @Test
    fun anAlbumAndItsSongsStayWhereTheyAre() = assertTheAlbumStays("search-album-gone")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun anAlbumStaysInGermanOnANarrowPhone() = assertTheAlbumStays("search-album-gone-320-de")

    /** The words at rest have no room beside each other here, those of a live list would. */
    @Test
    @Config(qualifiers = "de-w412dp-h915dp-xhdpi")
    fun anAlbumStaysInGerman() = assertTheAlbumStays("search-album-gone-412-de")

    private fun assertTheAlbumStaysOverATurn() {
        lastUpdate.value = 41
        compose.setContent(albumSheet)
        compose.focusSheet()
        fun assertIsThere() {
            albumButton(named).performScrollTo().assertIsDisplayed()
            compose.onNodeWithText(tracks[1].title, useUnmergedTree = true).performScrollTo().assertIsDisplayed()
        }
        assertIsThere()
        repeat(2) {
            compose.turnPhone(albumSheet)
            assertIsThere()
        }
        assertEquals(0, closed)
    }

    @Test
    fun anAlbumStaysWhenThePhoneIsTurned() = assertTheAlbumStaysOverATurn()

    @Test
    fun anAlbumStaysWhenThePhoneIsTurnedWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        assertTheAlbumStaysOverATurn()
    }
}
