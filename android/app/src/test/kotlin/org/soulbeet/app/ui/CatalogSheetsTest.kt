package org.soulbeet.app.ui

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.CatalogPage
import org.soulbeet.app.MUSICBRAINZ
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.catalogAlbum
import org.soulbeet.app.catalogArtist
import org.soulbeet.app.catalogEnd
import org.soulbeet.app.catalogSong
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.CatalogPageSheet
import org.soulbeet.app.ui.screens.RemoteAlbumDetailSheet
import org.soulbeet.app.ui.screens.RemoteArtistDetailSheet
import org.soulbeet.app.ui.screens.RemoteSongSheet
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiCatalogWhy
import org.soulbeet.core.FfiOnlineArtistMatch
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

    private var complete = true

    private fun showArtist(artist: FfiOnlineArtistMatch = catalogArtist("Static Harbor")) = show {
        RemoteArtistDetailSheet(
            detail = RemoteArtistDetailUi(
                artist = artist,
                detail = FfiRemoteArtistDetail(
                    artist = artist,
                    provider = MUSICBRAINZ,
                    others = listOf(artist.copy(id = "other", disambiguation = "Brass band")),
                    topTracks = listOf("Tidal Memory", "Rust and Salt").map { catalogSong(it) },
                    albums = listOf("Driftwood Codes" to "Album", "Night Ferry Timetable" to "Single").map { (title, kind) ->
                        catalogAlbum(title).copy(id = title, releaseTypes = listOf(kind))
                    },
                    complete = complete,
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

    private fun showAlbum() = show {
        val songs = listOf("Tidal Memory", "Rust and Salt").map { catalogSong(it) }
        val page = RemoteAlbumDetailUi(catalogAlbum("Driftwood Codes"), tracks = songs, isLoading = false)
        RemoteAlbumDetailSheet(page, state, actions, onDismiss = {}, onRetry = {}, onSettings = {})
    }

    /** Two discs as they stand in the catalog: a number is missing, and one begins at 2. */
    private fun discs() = listOf(
        Triple("Tidal Memory", 1u, 1u), Triple("Rust and Salt", 1u, 3u), Triple("Lighthouse Arithmetic", 2u, 2u),
    ).map { (title, disc, position) -> catalogSong(title).copy(disc = disc, position = position) }

    private fun pressing() = catalogAlbum("Driftwood Codes").copy(country = "GB", format = "CD", edition = "Remastered")

    @Test
    fun anAlbumWithTwoDiscsHasAHeadingForEachAndItsOwnNumbers() {
        show {
            val page = RemoteAlbumDetailUi(pressing(), tracks = discs(), isLoading = false)
            RemoteAlbumDetailSheet(page, state, actions, onDismiss = {}, onRetry = {}, onSettings = {})
        }
        compose.focusSheet()
        compose.saveScreen("album-discs")
        val top = { text: String -> compose.onNodeWithText(text, useUnmergedTree = true).getUnclippedBoundsInRoot().top }
        val order = listOf("Disc 1", "Tidal Memory", "Rust and Salt", "Disc 2", "Lighthouse Arithmetic")
        assertEquals(order, order.sortedBy { top(it).value })
        for (number in listOf("1", "3", "2")) compose.onNodeWithText(number, useUnmergedTree = true).assertExists()
        compose.onNodeWithText("May 10, 2019 · United Kingdom · CD · Remastered".dotted()).assertExists()
    }

    @Test
    fun oneDiscNeedsNoHeading() {
        show {
            val songs = discs().take(2)
            val page = RemoteAlbumDetailUi(pressing().copy(country = "XE"), tracks = songs, isLoading = false)
            RemoteAlbumDetailSheet(page, state, actions, onDismiss = {}, onRetry = {}, onSettings = {})
        }
        compose.onNodeWithText("Disc", substring = true).assertDoesNotExist()
        compose.onNodeWithText("Europe", substring = true).assertExists()
    }

    @Test
    fun anEditionThatIsGoneKeepsItsNamesAndOffersTheOthers() {
        val pressed = mutableListOf<String>()
        show {
            val gone = catalogEnd(FfiCatalogWhy.NOT_THERE, words = "Driftwood Codes")
            RemoteAlbumDetailSheet(
                RemoteAlbumDetailUi(pressing(), isLoading = false, miss = gone), state,
                CatalogActions(chooseEdition = { pressed += it.title }), onDismiss = {}, onRetry = {}, onSettings = {},
            )
        }
        compose.focusSheet()
        compose.saveScreen("album-gone")
        compose.onNodeWithText("Static Harbor").assertExists()
        compose.onNodeWithText("Not in the catalog").assertExists()
        compose.onNodeWithText("Other editions").performClick()
        assertEquals(listOf("Driftwood Codes"), pressed)
    }

    private fun button(name: String) = compose.onNodeWithContentDescription(name)

    @Test
    fun anArtistShowsSongsAndAlbumsAsRowsThatOpen() {
        showArtist()
        compose.saveScreen("artist")
        compose.onNodeWithText("Tidal Memory").performClick()
        compose.onNodeWithText("Night Ferry Timetable").performClick()
        compose.onNodeWithText("Static Harbor (Brass band)").performClick()
        assertEquals(listOf("open Tidal Memory", "open Night Ferry Timetable", "artist other"), asked)
        asked.clear()
        button("Download and play Tidal Memory").performClick()
        button("Download Night Ferry Timetable").performClick()
        assertEquals(listOf("press Tidal Memory", "press Night Ferry Timetable"), asked)
    }

    /** The one button of the album page in the library, in the place of the download. */
    @Test
    fun anAlbumOfTheLibraryHasThePlayButtonOfItsPageThereAndNothingMovesWhenItComes() {
        val album = catalogAlbum("Driftwood Codes")
        val own = FfiAlbum(
            id = "own", name = album.title, artistId = "a", artistName = album.artist, year = 2019L, genre = null, songCount = 3L,
            durationSecs = 0L, coverArtId = null, starred = false, createdAt = null, updatedAt = 0L, libraryKey = album.libraryKey,
        )
        var state by mutableStateOf(state)
        val page = RemoteAlbumDetailUi(album, tracks = listOf(catalogSong("Tidal Memory")), isLoading = false)
        val plays = CatalogActions(playAlbum = { asked += "play ${it.title}" }, pressAlbum = { asked += "press ${it.title}" })
        show { RemoteAlbumDetailSheet(page, state, plays, onDismiss = {}, onRetry = {}, onSettings = {}) }
        fun places() = listOf(compose.onNodeWithText("Driftwood Codes"), button("More options for Driftwood Codes"))
            .map { it.getUnclippedBoundsInRoot() }
        val before = places()
        val download = button("Download Driftwood Codes").getUnclippedBoundsInRoot()

        state = state.copy(albums = listOf(own))
        val play = compose.onNodeWithText("Play")
        assertEquals(before, places())
        assertEquals(download.right, play.getUnclippedBoundsInRoot().right)
        play.assertHeightIsEqualTo(48.dp).performClick()
        assertEquals(listOf("play Driftwood Codes"), asked)
    }

    @Test
    fun anAnswerFromAnOlderServerStillSaysHowManyFansThereAre() {
        showArtist(catalogArtist("Static Harbor").copy(fanCount = 42_500uL, provider = "deezer"))
        compose.onNodeWithText("42.5K fans", substring = true).assertExists()
    }

    @Test
    fun aSongWithoutAnAlbumShowsAllThatIsKnownOfIt() {
        showSong()
        compose.saveScreen("song")
        compose.onNodeWithText("Live · 2019 · 03:34").assertIsDisplayed()
        compose.onNodeWithText("Static Harbor").performClick()
        button("More options for Tidal Memory").performClick()
        compose.onNodeWithText("See album").assertDoesNotExist()
        compose.onNodeWithText("Download only").performClick()
        assertEquals(listOf("artist Static Harbor", "get Tidal Memory false"), asked)
    }

    @Test
    fun theReleasesSayYearAndKindAndHaveATabForEachKind() {
        complete = false
        showArtist()
        compose.onNodeWithText("2019 · Album").assertExists()
        compose.onNodeWithText("2019 · Single").assertExists()
        compose.onNodeWithText("Not all are listed").assertExists()
        compose.onNode(hasText("EPs") and isSelectable()).assertDoesNotExist()
        val singles = compose.onNode(hasText("Singles") and isSelectable())
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Singles") and isSelectable())
        singles.performClick().assertIsSelected()
        compose.onNodeWithText("Driftwood Codes").assertDoesNotExist()
        compose.onNodeWithText("Night Ferry Timetable").assertExists()
        compose.saveScreen("artist-singles")
        complete = true
        showArtist()
        compose.onNodeWithText("Not all are listed").assertDoesNotExist()
    }

    /** The page below is where it was left, and what opened the other one has the focus. */
    @Test
    fun backFromAnAlbumLeadsToTheRowOfTheArtistThatOpenedIt() {
        // A button takes the focus only from a keyboard.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        val artist = catalogArtist("Static Harbor")
        val albums = List(20) { catalogAlbum("Album $it").copy(id = "$it") }
        val page = RemoteArtistDetailUi(
            artist = artist,
            detail = FfiRemoteArtistDetail(artist = artist, provider = MUSICBRAINZ, others = emptyList(), topTracks = emptyList(), albums = albums),
            isLoading = false,
            turn = 1L,
        )
        var pages by mutableStateOf<List<CatalogPage>>(listOf(page))
        val opens = CatalogActions(openAlbum = { pages = pages + RemoteAlbumDetailUi(it, isLoading = false, turn = 2L) })
        show { CatalogPageSheet(pages, state, opens, onBack = { pages = pages.dropLast(1) }, onRetry = {}, onSettings = {}) }
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Album 15"))
        val before = compose.onNodeWithText("Album 15").getUnclippedBoundsInRoot()
        compose.onNodeWithText("Album 15").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Album 14").assertDoesNotExist()
        // The way back names the artist.
        compose.onNodeWithText("Static Harbor", useUnmergedTree = false).assertExists()
        pages = pages.dropLast(1)
        compose.waitForIdle()
        compose.focusSheet()
        val row = compose.onNodeWithText("Album 15")
        assertEquals(before, row.getUnclippedBoundsInRoot())
        row.assertIsFocused()
    }

    /** An artist whose albums [titles] are there while more are looked up. */
    private fun artistWith(vararg titles: String, songs: Int = 1, pending: Boolean = false): FfiRemoteArtistDetail {
        val albums = titles.map { catalogAlbum(it).copy(id = it, releaseTypes = listOf("Album")) }
        return FfiRemoteArtistDetail(
            artist = catalogArtist("Static Harbor"), provider = MUSICBRAINZ, others = emptyList(),
            topTracks = List(songs) { catalogSong("Song $it") }, albums = albums, albumsPending = pending,
        )
    }

    private fun top(title: String) = compose.onNodeWithText(title).getUnclippedBoundsInRoot().top

    private fun lateAlbums(name: String) {
        val titles = arrayOf("Driftwood Codes", "Night Ferry Timetable")
        var page by mutableStateOf(RemoteArtistDetailUi(catalogArtist("Static Harbor"), turn = 1L))
        show {
            CatalogPageSheet(
                listOf(page), state, actions, onBack = {}, onRetry = {}, onSettings = {},
                onAlbumsSeen = { page = page.copy(hasSeenAlbums = true) },
                onShowLate = { page = page.withLate() },
            )
        }
        page = page.taking(artistWith(*titles, pending = true))
        compose.waitForIdle()
        compose.saveScreen("$name-before")
        val before = titles.map(::top)

        page = page.taking(artistWith("Undertow", *titles, "Copper Season"))
        compose.waitForIdle()
        assertEquals("nothing moves", before, titles.map(::top))
        compose.onNodeWithText("Undertow").assertDoesNotExist()
        compose.saveScreen("$name-found")

        compose.onNodeWithText("Show 2 more").assertHeightIsAtLeast(48.dp).performClick()
        compose.waitForIdle()
        compose.saveScreen("$name-shown")
        compose.onNodeWithText("Show 2 more").assertDoesNotExist()
        val list = compose.onNode(hasScrollToNodeAction())
        list.performScrollToNode(hasText("Undertow"))
        compose.onNodeWithText("Undertow").assertIsDisplayed()
        assertEquals(listOf("Undertow", "Copper Season") + titles, page.detail?.albums?.map { it.title })
        assertEquals(emptyList<String>(), asked)
    }

    @Test
    fun albumsThatComeLateAreOfferedAndMoveNothing() = lateAlbums("artist-late")

    @Test @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun albumsThatComeLateFitASmallGermanPhone() {
        var page by mutableStateOf(RemoteArtistDetailUi(catalogArtist("Static Harbor"), hasSeenAlbums = true))
        page = page.taking(artistWith("Driftwood Codes", pending = true))
        page = page.copy(detail = page.detail).taking(artistWith("Undertow", "Driftwood Codes"))
        show { CatalogPageSheet(listOf(page), state, actions, onBack = {}, onRetry = {}, onSettings = {}) }
        compose.onNodeWithText("Noch 1 zeigen").assertIsDisplayed()
        compose.saveScreen("artist-late-320-de")
    }

    @Test
    fun albumsBelowTheScreenJustTakeTheirPlace() {
        var page by mutableStateOf(RemoteArtistDetailUi(catalogArtist("Static Harbor"), turn = 1L))
        show {
            CatalogPageSheet(
                listOf(page), state, actions, onBack = {}, onRetry = {}, onSettings = {},
                onAlbumsSeen = { page = page.copy(hasSeenAlbums = true) },
            )
        }
        page = page.taking(artistWith("Driftwood Codes", songs = 30, pending = true))
        compose.waitForIdle()
        page = page.taking(artistWith("Undertow", "Driftwood Codes", songs = 30))
        compose.waitForIdle()
        assertEquals(0, page.late.size)
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Undertow"))
        compose.onNodeWithText("Undertow").assertIsDisplayed()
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

    @Test
    fun theNumbersOfTheSongsStandOnTheMarginLikeTheirHeading() {
        showAlbum()
        // Where the letters begin. A word can stand in the middle of its cell.
        fun start(word: String): Float {
            val node = compose.onNodeWithText(word, useUnmergedTree = true)
            val layouts = mutableListOf<TextLayoutResult>()
            node.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            return node.fetchSemanticsNode().boundsInRoot.left + layouts.single().getLineLeft(0)
        }
        for (number in listOf("1", "2")) assertEquals(number, start("Tracks"), start(number), 1f)
    }

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun largeTextOnASmallPhone() = everythingIsInReach("artist-320-large-text")

    @Test @Config(sdk = [34], qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun aPhoneThatWasTurned() = everythingIsInReach("artist-landscape")

    @Test
    fun anArtistStaysOpenWhenThePhoneIsTurned() = staysWhenTurned(1f, ::showArtist, "Tidal Memory")

    @Test
    fun anAlbumStaysOpenWhenThePhoneIsTurned() = staysWhenTurned(1f, ::showAlbum, "Tidal Memory")

    @Test
    fun anAlbumStaysOpenWhenThePhoneIsTurnedWithLargeText() = staysWhenTurned(2f, ::showAlbum, "Driftwood Codes")

    @Test
    fun aSongStaysOpenWhenThePhoneIsTurned() = staysWhenTurned(1f, ::showSong, "Tidal Memory")

    @Test
    fun aSongStaysOpenWhenThePhoneIsTurnedWithLargeText() = staysWhenTurned(2f, ::showSong, "Tidal Memory")

    @Test @Config(sdk = [34], qualifiers = "en-w1280dp-h800dp-land-xhdpi")
    fun tablet() = everythingIsInReach("artist-tablet")

    /** The dot stands on the line of the word before it. */
    private fun String.dotted() = replace(" ·", "\u00A0·")
}
