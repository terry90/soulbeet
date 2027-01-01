package org.soulbeet.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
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
import org.soulbeet.app.CatalogAsk
import org.soulbeet.app.CatalogSearch
import org.soulbeet.app.answered
import org.soulbeet.app.MUSICBRAINZ
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.catalogArtist
import org.soulbeet.app.catalogEnd
import org.soulbeet.app.catalogSong
import org.soulbeet.app.catalogTabs
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.CatalogNoticeActions
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.RemoteAlbumDetailSheet
import org.soulbeet.app.ui.screens.RemoteArtistDetailSheet
import org.soulbeet.app.ui.screens.SearchMore
import org.soulbeet.app.ui.screens.SearchScreen
import org.soulbeet.app.ui.screens.SearchTopBar
import org.soulbeet.core.FfiCatalogGap
import org.soulbeet.core.FfiCatalogTabs
import org.soulbeet.core.FfiCatalogWhy
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiTrack

/** SOULBEET_SCREENSHOT_DIR saves every state of the card. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class CatalogOutageTest {
    @get:Rule val compose = createComposeRule()

    private val pressed = mutableListOf<String>()
    private val isHeading = SemanticsMatcher.keyIsDefined(SemanticsProperties.Heading)
    private val asked = CatalogSearch().begin(CatalogAsk("static harbor"))
    private val slow = asked.missed(catalogEnd(FfiCatalogWhy.TIMED_OUT))
    private val album = FfiOnlineAlbumMatch(
        "album-1", "Driftwood Codes", "Static Harbor", null, "2019-03-01", null, null, emptyList(), 3u, MUSICBRAINZ,
    )
    private val library = found(listOf(song("Tidal Memory"), song("Rust and Salt")))
    private var isTyping = false
    private val state = mutableStateOf(AppUiState(searchQuery = "static harbor", searchResults = library, catalog = slow))

    private fun song(title: String) = FfiTrack(
        id = title, title = title, artistId = null, artistName = "Static Harbor", albumId = null,
        albumName = "Driftwood Codes", trackNumber = 1L, discNumber = 1L, durationSecs = 214L, year = 2019L,
        genre = null, bitRate = 900L, suffix = "flac", contentType = "audio/flac", sizeBytes = 20_000_000L,
        coverArtId = null, path = null, starred = false, userRating = 0L, playCount = 0L, lastPlayedAt = null,
        musicbrainzId = null, isDiscovery = false, rgTrackGain = null, rgAlbumGain = null, rgTrackPeak = null,
        rgAlbumPeak = null, updatedAt = 0L,
    )

    private fun found(
        tracks: List<FfiTrack> = emptyList(),
        albums: List<FfiOnlineAlbumMatch> = emptyList(),
        provider: String = MUSICBRAINZ,
    ) =
        FfiSearchResults(
            "static harbor", false, 0uL, tracks, emptyList(), emptyList(), emptyList(), albums, emptyList(),
            provider, false,
        )

    private fun show(first: AppUiState = state.value) {
        state.value = first
        compose.setContent {
            SoulbeetTheme {
                Column(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                    SearchTopBar(
                        query = state.value.searchQuery,
                        offlineOnly = state.value.config.offlineOnly,
                        busy = state.value.isSearching || state.value.catalog.isRunning,
                        onQueryChange = {}, onSubmit = {},
                        onTyping = { isTyping = it },
                    ) {
                        SearchMore(
                            offline = state.value.offlineShown, unreadNotifications = 0, activeTransfers = 0,
                            needsAttentionTransfers = 0, showConnectAction = false, isRemoteControlling = false,
                            onOpenConnect = {}, onOpenNotifications = {}, onOpenTransfers = {},
                            onGoOnline = {}, onOpenSettings = {},
                        )
                    }
                    SearchScreen(
                        state = state.value,
                        artAuthority = "test",
                        bottomContentPadding = PaddingValues(),
                        onSubmitQuery = {}, onClearRecents = {}, onSelectFilter = {},
                        onPlayTrack = { pressed += "play ${it.title}" }, onPressTrack = {}, onAddToPlaylist = {},
                        onShareTrack = {}, onOpenAlbum = {}, onOpenArtist = {}, onOpenPlaylist = {},
                        isTyping = { isTyping },
                        catalog = CatalogActions(),
                        onSearchDeepCatalog = { pressed += "deeper" },
                        noticeActions = CatalogNoticeActions(
                            onTryAgain = { pressed += "again" },
                            onMusicBrainz = { pressed += "musicbrainz" },
                            onDefault = { pressed += "default" },
                            onTrySources = { pressed += "source" },
                            onSettings = { pressed += "settings" },
                            onShowAll = { pressed += "all" },
                        ),
                    )
                }
            }
        }
    }

    private fun turnTo(change: AppUiState.() -> AppUiState) {
        compose.runOnIdle { state.value = state.value.change() }
        compose.waitForIdle()
    }

    private fun button(text: String) = compose.onNode(hasText(text) and hasClickAction())

    /** How many pixels at the height of [row] differ from the card, from [left] to [right]. */
    private fun drawnBetween(left: Dp, right: Dp, row: DpRect): Int {
        val screen = compose.drawScreen()
        return with(compose.density) {
            val card = screen.getPixel(left.roundToPx() + 1, row.top.roundToPx() + 1)
            (left.roundToPx() + 1 until right.roundToPx() - 1).sumOf { x ->
                (row.top.roundToPx() + 1 until row.bottom.roundToPx() - 1).count { y -> screen.getPixel(x, y) != card }
            }
        }
    }

    private fun spoken() = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion))
        .fetchSemanticsNodes().mapNotNull { it.config.getOrNull(SemanticsProperties.ContentDescription)?.single() }

    @Test
    fun aCatalogThatTookTooLongOffersThreeWaysOnAndTheLibraryStays() {
        show()
        compose.saveScreen("outage")
        compose.onNodeWithText("Catalog took too long").assertExists()
        compose.onNodeWithText("Catalog").assertDoesNotExist()
        compose.onNodeWithText("No matches", substring = true).assertDoesNotExist()
        for (word in listOf("Try again", "Search MusicBrainz", "Try sources")) {
            button(word).assertHeightIsAtLeast(48.dp).performClick()
        }
        compose.onNodeWithText("Tidal Memory").performClick()
        compose.runOnIdle { assertEquals(listOf("again", "musicbrainz", "source", "play Tidal Memory"), pressed) }

        val row = compose.onNodeWithText("Rust and Salt").getUnclippedBoundsInRoot()
        for (next in listOf(slow.again()!!, asked, slow, asked.answered(catalogTabs()))) {
            turnTo { copy(catalog = next) }
            assertEquals("the library moved", row, compose.onNodeWithText("Rust and Salt").getUnclippedBoundsInRoot())
        }
    }

    @Test
    fun whileItAsksAgainTheCardStaysAndTakesNoSecondPress() {
        show()
        val before = button("Try again").getUnclippedBoundsInRoot()
        turnTo { copy(catalog = slow.again()!!) }
        compose.mainClock.autoAdvance = false
        compose.mainClock.advanceTimeBy(1_800)
        compose.saveScreen("outage-again")
        assertEquals(before, button("Try again").getUnclippedBoundsInRoot())
        button("Try again").assert(hasStateDescription("Loading...")).performClick()
        button("Search MusicBrainz").assertIsNotEnabled().performClick()
        button("Try sources").assertIsEnabled().performClick()

        val link = button("Try sources").getUnclippedBoundsInRoot()
        val word = button("Search MusicBrainz").getUnclippedBoundsInRoot()
        assertEquals("nothing turns yet", 0, drawnBetween(word.right, link.left, word))
        turnTo { copy(catalog = slow.askMusicBrainz()!!) }
        compose.mainClock.advanceTimeBy(1_800)
        compose.saveScreen("outage-musicbrainz")
        assertTrue("no sign of the search beside the word", drawnBetween(word.right, link.left, word) > 20)
        button("Search MusicBrainz").assert(hasStateDescription("Loading...")).performClick()
        button("Try again").assertIsNotEnabled()
        assertEquals("the words move", link, button("Try sources").getUnclippedBoundsInRoot())
        compose.runOnIdle { assertEquals("it asks nobody", listOf("source"), pressed) }
    }

    @Test
    fun everyKindOfEmptyHasItsOwnWords() {
        val answered = { what: FfiCatalogTabs -> asked.answered(what) }
        val other = catalogTabs(
            albums = catalogEnd(FfiCatalogWhy.OTHER_TAB), artists = catalogEnd(FfiCatalogWhy.FAILED),
        )
        val songs = library.copy(onlineTracks = listOf(catalogSong("Codes of the Tide")))
        show()
        val cases = listOf(
            Triple("failed", asked.missed(catalogEnd(FfiCatalogWhy.FAILED, offersMusicBrainz = false)), "Couldn’t reach the catalog"),
            Triple("none", answered(catalogTabs(catalogEnd(FfiCatalogWhy.NOTHING))), "No catalog matches"),
            Triple("owned", answered(catalogTabs(catalogEnd(FfiCatalogWhy.ALL_OWNED))), "Already in your library"),
            Triple("signed-out", asked.missed(catalogEnd(FfiCatalogWhy.SIGNED_OUT)), "Session expired. Please log in again."),
            Triple("no-server", asked.missed(catalogEnd(FfiCatalogWhy.NOT_CONNECTED)), "No server connected"),
        )
        for ((name, catalog, title) in cases) {
            turnTo { copy(catalog = catalog, searchFilter = SearchFilter.ALL) }
            compose.saveScreen("outage-$name")
            compose.onNodeWithText(title).assertExists()
            assertTrue(name, spoken().any { it.startsWith(title) })
        }
        button("Open Settings").performClick()
        turnTo { copy(catalog = answered(other), searchResults = songs, searchFilter = SearchFilter.ALBUMS) }
        compose.saveScreen("outage-other-tab")
        compose.onNodeWithText("No albums in the catalog").assertExists()
        button("Show all").performClick()
        turnTo { copy(searchFilter = SearchFilter.ARTISTS) }
        compose.onNodeWithText("Couldn’t reach the catalog").assertExists()
        // Only MusicBrainz was asked, so there is a way back.
        val nothing = catalogEnd(FfiCatalogWhy.NOTHING, wasMusicBrainz = true)
        val deep = CatalogSearch().begin(CatalogAsk("static harbor", MUSICBRAINZ)).answered(catalogTabs(nothing))
        turnTo { copy(catalog = deep, searchResults = library, searchFilter = SearchFilter.ALL) }
        button("Return to default catalog").performClick()
        compose.runOnIdle { assertEquals(listOf("settings", "all", "default"), pressed) }
    }

    @Test
    fun theEndIsSpokenOnceAndAgainAfterAnotherTry() {
        show()
        val late = "Catalog took too long. "
        assertTrue(spoken().single().startsWith(late))
        turnTo { copy(catalog = slow.again()!!) }
        assertEquals("nothing while it asks", listOf(""), spoken())
        turnTo { copy(catalog = slow) }
        assertTrue(spoken().single().startsWith(late))
        turnTo { copy(catalog = asked.answered(catalogTabs()), searchResults = found(albums = listOf(album))) }
        assertEquals(listOf("Catalog. 1 match"), spoken())
    }

    @Test
    fun everyEndIsHeardOnceAndNothingWhileTheListenerTypes() {
        val two = found(library.localTracks, listOf(album, album.copy(id = "album-2", title = "Ferry Lights")))
        val partial = catalogTabs(
            tracks = catalogEnd(FfiCatalogWhy.FAILED),
            artists = catalogEnd(FfiCatalogWhy.OTHER_TAB),
            gap = FfiCatalogGap.TRACKS,
        )
        val ends = listOf(
            Triple("Catalog. 2 matches", SearchFilter.ALL, asked.answered(catalogTabs()) to two),
            Triple("Catalog. 2 matches. Tracks couldn’t be loaded.", SearchFilter.ALL, asked.answered(partial) to two),
            Triple("Couldn’t reach the catalog. ", SearchFilter.TRACKS, asked.answered(partial) to two),
            Triple("No artists in the catalog. ", SearchFilter.ARTISTS, asked.answered(partial) to two),
            Triple("No catalog matches. ", SearchFilter.ALL, asked.answered(catalogTabs(catalogEnd(FfiCatalogWhy.NOTHING))) to library),
            Triple("Catalog took too long. ", SearchFilter.ALL, slow to library),
            Triple(
                "Couldn’t reach the catalog. ", SearchFilter.ALL,
                asked.missed(catalogEnd(FfiCatalogWhy.FAILED)) to library,
            ),
            Triple(
                "No server connected. ", SearchFilter.ALL,
                asked.missed(catalogEnd(FfiCatalogWhy.NOT_CONNECTED)) to library,
            ),
        )
        show()
        for ((words, tab, end) in ends) {
            for (typed in listOf("static h", "static harbor")) {
                turnTo { copy(searchQuery = typed, searchFilter = tab, catalog = catalog.begin(CatalogAsk(typed))) }
                assertEquals("$words while typing", listOf(""), spoken())
            }
            val (catalog, results) = end
            turnTo { copy(catalog = catalog, searchResults = results) }
            val said = spoken()
            assertTrue("$words: $said", said.single().startsWith(words))
            // One album comes into the library, which is no news about the search.
            turnTo { copy(searchResults = results.copy(onlineAlbums = results.onlineAlbums.dropLast(1))) }
            assertEquals(said, spoken())
        }
    }

    @Test
    fun theFocusGoesToTheRowsOnlyAfterAPressOnTheCard() {
        show()
        val rows = found(library.localTracks, listOf(album))
        val field = compose.onNode(hasSetTextAction())
        field.performClick().assertIsFocused()
        turnTo { copy(catalog = asked) }
        turnTo { copy(catalog = asked.answered(catalogTabs()), searchResults = rows) }
        field.assertIsFocused()

        turnTo { copy(catalog = slow, searchResults = library) }
        button("Try again").performClick()
        turnTo { copy(catalog = slow.again()!!) }
        turnTo { copy(catalog = asked.answered(catalogTabs()), searchResults = rows) }
        compose.onNodeWithText("Catalog").assertIsFocused()
        field.assertIsNotFocused()
        compose.saveScreen("outage-found")
    }

    @Test
    fun theFieldKeepsTheFocusWhenItIsTappedWhileTheCatalogIsAskedAgain() {
        show()
        button("Try again").performClick()
        turnTo { copy(catalog = slow.again()!!) }
        val field = compose.onNode(hasSetTextAction())
        field.performClick().assertIsFocused()
        turnTo { copy(catalog = asked.answered(catalogTabs()), searchResults = found(library.localTracks, listOf(album))) }
        compose.onNodeWithText("Catalog").assertExists()
        field.assertIsFocused()
    }

    @Test
    fun theTitleOfTheCardTakesTheFocusWhenTryAgainFindsNothing() {
        show()
        button("Try again").performClick()
        turnTo { copy(catalog = slow.again()!!) }
        turnTo { copy(catalog = asked.answered(catalogTabs(catalogEnd(FfiCatalogWhy.NOTHING)))) }
        compose.onNodeWithText("No catalog matches").assertIsFocused()
    }

    @Test
    fun theHeadingTakesTheFocusAfterShowAll() {
        val songs = List(30) { song("Tide ${it + 1}") }
        val tabs = catalogTabs(tracks = catalogEnd(FfiCatalogWhy.ALL_OWNED, offersAll = true))
        show(state.value.copy(catalog = asked.answered(tabs), searchFilter = SearchFilter.TRACKS))
        compose.onNodeWithText("Already in your library").assertExists()
        compose.onNodeWithText("The catalog has nothing else", substring = true).assertDoesNotExist()
        compose.saveScreen("outage-owned-tab")
        for (tracks in listOf(library.localTracks, songs)) {
            turnTo { copy(searchFilter = SearchFilter.TRACKS, searchResults = found(tracks, listOf(album))) }
            compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Show all"))
            button("Show all").performClick()
            turnTo { copy(searchFilter = SearchFilter.ALL) }
            compose.onNodeWithText("Catalog").assertIsDisplayed().assertIsFocused()
        }
    }

    @Test
    fun aMissingPartIsToldBelowTheRowsWhichStayWhileItIsAskedAgain() {
        val partly = asked.answered(catalogTabs(tracks = catalogEnd(FfiCatalogWhy.FAILED), gap = FfiCatalogGap.TRACKS))
        show(state.value.copy(catalog = partly, searchResults = found(library.localTracks, listOf(album))))
        compose.saveScreen("outage-gap")
        compose.onNodeWithText("Tracks couldn’t be loaded.").assertIsDisplayed()
        val row = compose.onNodeWithText("Driftwood Codes").getUnclippedBoundsInRoot()
        val sources = button("Try sources").getUnclippedBoundsInRoot()
        button("Try again").assertHeightIsAtLeast(48.dp).performClick()
        turnTo { copy(catalog = partly.again()!!) }
        compose.mainClock.autoAdvance = false
        button("Try again").assert(hasStateDescription("Loading...")).performClick()
        assertEquals(row, compose.onNodeWithText("Driftwood Codes").getUnclippedBoundsInRoot())
        assertEquals(sources, button("Try sources").getUnclippedBoundsInRoot())
        button("Try sources").assertIsEnabled().performClick()
        assertEquals(listOf("again", "source"), pressed)
        compose.mainClock.autoAdvance = true
        turnTo { copy(catalog = asked.answered(catalogTabs())) }
        button("Try again").assertDoesNotExist()
        compose.onNodeWithText("Catalog").assertIsFocused()
    }

    @Test
    fun theFocusFollowsWhatStandsThereAfterTheLineOfMusicBrainz() {
        // Only an older server answers from another catalog.
        show(state.value.copy(catalog = asked.answered(catalogTabs()), searchResults = found(albums = listOf(album), provider = "deezer")))
        button("Search MusicBrainz").performClick()
        val deeper = state.value.catalog.begin(CatalogAsk("static harbor", MUSICBRAINZ))
        turnTo { copy(catalog = deeper) }
        compose.onNodeWithText("Catalog").assertIsFocused()
        turnTo { copy(catalog = deeper.missed(catalogEnd(FfiCatalogWhy.FAILED, offersMusicBrainz = false))) }
        compose.onNodeWithText("Couldn’t reach the catalog").assertIsFocused()

        // Later, for other words, nothing is taken from the listener.
        val field = compose.onNode(hasSetTextAction())
        field.performClick()
        turnTo { copy(searchQuery = "codes", catalog = catalog.begin(CatalogAsk("codes"))) }
        turnTo { copy(catalog = catalog.missed(catalogEnd(FfiCatalogWhy.TIMED_OUT, words = "codes"))) }
        field.assertIsFocused()
    }

    @Test
    @Config(qualifiers = "en-w320dp-h700dp-xhdpi", fontScale = 2f)
    fun theSentenceIsWholeOnASmallPhoneWithLargeText() {
        show()
        val sentence = compose.onNodeWithText("search another source", substring = true, useUnmergedTree = true)
        val layouts = mutableListOf<TextLayoutResult>()
        sentence.performSemanticsAction(GetTextLayoutResult) { it(layouts) }
        assertFalse("cut after ${layouts.single().lineCount} lines", layouts.single().hasVisualOverflow)
        val list = compose.onNode(hasScrollToIndexAction())
        list.performScrollToNode(hasText("Try sources"))
        list.performTouchInput { swipeUp() }
        compose.saveScreen("outage-320-large-end")
        button("Try sources").assertIsDisplayed().performClick()
        assertEquals(listOf("source"), pressed)
    }

    @Test
    fun theCardWaitsForTheLibraryAndGoesWhenOfflineOnlyIsOn() {
        show(state.value.copy(isSearching = true, searchResults = null))
        compose.onNodeWithText("Catalog took too long").assertDoesNotExist()
        turnTo { copy(isSearching = false, searchResults = library) }
        compose.onNodeWithText("Catalog took too long").assertExists()
        turnTo { copy(config = config.copy(offlineOnly = true)) }
        compose.onNodeWithText("Catalog took too long").assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h700dp-xhdpi", fontScale = 2f)
    fun theLongestWordsFitAtTwiceTheSize() {
        show()
        compose.saveScreen("outage-ru-320-large")
        for (node in compose.onAllNodes(hasClickAction()).fetchSemanticsNodes()) {
            val bounds = node.boundsInRoot
            assertTrue("$bounds", bounds.left >= 0f && bounds.right <= with(compose.density) { 320.dp.toPx() } + 1f)
        }
    }

    @Test
    fun theWidestLanguageKeepsTheButtonOnOneLine() {
        RuntimeEnvironment.setQualifiers("+es-w320dp")
        show()
        compose.saveScreen("outage-es-320")
        val height = compose.onNode(hasText("Reintentar") and hasClickAction()).getUnclippedBoundsInRoot()
        assertEquals(48.dp, height.bottom - height.top)
    }

    @Test
    fun anAlbumOfTheCatalogThatDidNotOpenCanBeAskedForAgain() {
        val detail = mutableStateOf(RemoteAlbumDetailUi(album, isLoading = false, miss = catalogEnd(FfiCatalogWhy.FAILED, words = "Driftwood Codes")))
        compose.setContent {
            SoulbeetTheme {
                RemoteAlbumDetailSheet(
                    detail = detail.value, state = AppUiState(), actions = CatalogActions(), onDismiss = {},
                    onRetry = { pressed += "again" }, onSettings = { pressed += "settings" },
                )
            }
        }
        compose.focusSheet()
        compose.saveScreen("outage-album")
        compose.onNodeWithText("Couldn’t reach the catalog").assertExists()
        compose.onNodeWithText("Try sources").assertDoesNotExist()
        button("Try again").performClick()
        compose.runOnIdle { detail.value = detail.value.copy(isLoading = true) }
        compose.waitForIdle()
        compose.mainClock.autoAdvance = false
        button("Try again").performClick()
        compose.runOnIdle { assertEquals(listOf("again"), pressed) }
        compose.runOnIdle { detail.value = detail.value.copy(isLoading = false, miss = catalogEnd(FfiCatalogWhy.NOT_THERE, words = "Driftwood Codes")) }
        compose.mainClock.autoAdvance = true
        compose.waitForIdle()
        button("Try again").assertDoesNotExist()
        compose.onNode(hasText("Driftwood Codes") and isHeading).assertIsFocused()
    }

    @Test
    fun anArtistThatOpensAfterAnotherTryHasTheFocusOnTheName() {
        val artist = catalogArtist("Static Harbor")
        val missed = RemoteArtistDetailUi(artist, isLoading = false, miss = catalogEnd(FfiCatalogWhy.TIMED_OUT))
        val detail = mutableStateOf(missed)
        compose.setContent {
            SoulbeetTheme {
                RemoteArtistDetailSheet(
                    detail = detail.value, state = AppUiState(), actions = CatalogActions(), onDismiss = {},
                    onRetry = { pressed += "again" }, onSettings = {},
                )
            }
        }
        compose.focusSheet()
        compose.saveScreen("outage-artist")
        button("Try again").performClick()
        compose.runOnIdle { detail.value = missed.copy(isLoading = true) }
        compose.runOnIdle {
            detail.value = missed.copy(
                miss = null, detail = FfiRemoteArtistDetail(artist, MUSICBRAINZ, emptyList(), emptyList(), listOf(album)),
            )
        }
        compose.waitForIdle()
        compose.onNode(hasText("Static Harbor") and isHeading).assertIsFocused()
        assertEquals(listOf("again"), pressed)
    }
}
