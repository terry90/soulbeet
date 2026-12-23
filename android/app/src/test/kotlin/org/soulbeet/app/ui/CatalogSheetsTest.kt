package org.soulbeet.app.ui

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.catalogAlbum
import org.soulbeet.app.catalogArtist
import org.soulbeet.app.catalogSong
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.RemoteArtistDetailSheet
import org.soulbeet.app.ui.screens.RemoteSongSheet
import org.soulbeet.core.FfiRemoteArtistDetail

/** The pages of the catalog only show something until one of the named buttons is pressed. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class CatalogSheetsTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val asked = mutableListOf<String>()
    private val actions = CatalogActions(
        pressSong = { asked += "press ${it.title}" },
        pressAlbum = { asked += "press ${it.title}" },
        getSong = { song, play -> asked += "get ${song.title} $play" },
        chooseSong = { asked += "sources ${it.title}" },
        openSong = { asked += "open ${it.title}" },
        openAlbum = { asked += "open ${it.title}" },
        openArtist = { asked += "artist ${it.id}" },
        openArtistNamed = { _, name, _ -> asked += "artist $name" },
    )
    private val state = AppUiState(folder = FolderCheck.READY)

    private fun show(sheet: @Composable () -> Unit) {
        compose.runOnUiThread { compose.activity.setContent { SoulbeetTheme { sheet() } } }
        compose.focusSheet()
    }

    /** What is open is known to the view model, which outlives the activity. */
    private fun staysWhenTurned(fontScale: Float, show: () -> Unit, title: String) {
        RuntimeEnvironment.setFontScale(fontScale)
        show()
        for (side in listOf("w844dp-h390dp-land", "w390dp-h844dp-port")) {
            RuntimeEnvironment.setQualifiers("+$side")
            compose.activityRule.scenario.recreate()
            show()
            button("More options for $title").assertIsDisplayed()
        }
        assertEquals(emptyList<String>(), asked)
    }

    private fun showArtist() = show {
        val artist = catalogArtist("Static Harbor")
        RemoteArtistDetailSheet(
            detail = RemoteArtistDetailUi(
                artist = artist,
                detail = FfiRemoteArtistDetail(
                    artist = artist,
                    provider = "deezer",
                    others = listOf(artist.copy(id = "other", disambiguation = "Brass band")),
                    topTracks = listOf("Tidal Memory", "Rust and Salt").map { catalogSong(it) },
                    albums = listOf("Driftwood Codes", "Night Ferry Timetable").map { catalogAlbum(it).copy(id = it) },
                ),
                isLoading = false,
            ),
            state = state,
            actions = actions,
            onDismiss = {},
            onRetry = {},
            onSettings = {},
        )
    }

    private fun showSong() = show {
        val song = catalogSong("Tidal Memory", album = "").copy(albumId = null, variantLabel = "Live")
        RemoteSongSheet(song, state, actions, onDismiss = {})
    }

    private fun button(name: String) = compose.onNodeWithContentDescription(name)

    @Test
    fun anArtistShowsSongsAndAlbumsAsRowsThatOpen() {
        showArtist()
        compose.saveScreen("artist")
        compose.onNodeWithText("42.5K fans", substring = true).assertExists()
        compose.onNodeWithText("Tidal Memory").performClick()
        compose.onNodeWithText("Night Ferry Timetable").performClick()
        compose.onNodeWithText("Static Harbor (Brass band)").performClick()
        assertEquals(listOf("open Tidal Memory", "open Night Ferry Timetable", "artist other"), asked)
        asked.clear()
        button("Download and play Tidal Memory").performClick()
        button("Download Night Ferry Timetable").performClick()
        assertEquals(listOf("press Tidal Memory", "press Night Ferry Timetable"), asked)
    }

    @Test
    fun aSongWithoutAnAlbumShowsAllThatIsKnownOfIt() {
        showSong()
        compose.saveScreen("song")
        compose.onNodeWithText("Live · 2019 · 03:34 · Deezer").assertIsDisplayed()
        compose.onNodeWithText("Static Harbor").performClick()
        button("More options for Tidal Memory").performClick()
        compose.onNodeWithText("See album").assertDoesNotExist()
        compose.onNodeWithText("Download only").performClick()
        assertEquals(listOf("artist Static Harbor", "get Tidal Memory false"), asked)
    }

    @Test
    fun aLongPressNamesTheButtonAndDownloadsNothing() {
        showSong()
        button("Download and play Tidal Memory").performTouchInput { longClick() }
        compose.onNodeWithText("Download and play Tidal Memory").assertExists()
        assertEquals(emptyList<String>(), asked)
    }

    private fun everythingIsInReach(name: String) {
        showArtist()
        compose.saveScreen(name)
        val list = compose.onNode(hasScrollToNodeAction())
        for (title in listOf("Rust and Salt", "Night Ferry Timetable")) {
            list.performScrollToNode(hasText(title))
            button("More options for $title").assertIsDisplayed().assertHeightIsAtLeast(48.dp)
        }
        button("Download Night Ferry Timetable").assertIsDisplayed().performClick()
        assertEquals(listOf("press Night Ferry Timetable"), asked)
    }

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun largeTextOnASmallPhone() = everythingIsInReach("artist-320-large-text")

    @Test @Config(sdk = [34], qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun aPhoneThatWasTurned() = everythingIsInReach("artist-landscape")

    @Test
    fun anArtistStaysOpenWhenThePhoneIsTurned() = staysWhenTurned(1f, ::showArtist, "Tidal Memory")

    @Test
    fun aSongStaysOpenWhenThePhoneIsTurned() = staysWhenTurned(1f, ::showSong, "Tidal Memory")

    @Test
    fun aSongStaysOpenWhenThePhoneIsTurnedWithLargeText() = staysWhenTurned(2f, ::showSong, "Tidal Memory")

    @Test @Config(sdk = [34], qualifiers = "en-w1280dp-h800dp-land-xhdpi")
    fun tablet() = everythingIsInReach("artist-tablet")
}
