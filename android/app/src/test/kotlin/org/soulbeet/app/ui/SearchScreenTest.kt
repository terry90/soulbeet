package org.soulbeet.app.ui

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasAnySibling
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppUiState
import org.soulbeet.app.CatalogAsk
import org.soulbeet.app.CatalogSearch
import org.soulbeet.app.MUSICBRAINZ
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.TrackAcquireState
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.catalogAlbum
import org.soulbeet.app.catalogArtist
import org.soulbeet.app.catalogRows
import org.soulbeet.app.catalogSong
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.CatalogNoticeActions
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.SearchMore
import org.soulbeet.app.ui.screens.SearchScreen
import org.soulbeet.app.ui.screens.SearchTopBar
import org.soulbeet.app.ui.screens.SearchView
import org.soulbeet.app.ui.screens.rememberSearchList
import org.soulbeet.core.FfiCatalogSection.ALBUMS
import org.soulbeet.core.FfiCatalogSection.ARTISTS
import org.soulbeet.core.FfiCatalogSection.TRACKS
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiTrack
import java.time.Duration
import java.util.Locale
import kotlin.math.abs
import org.robolectric.RuntimeEnvironment
import org.soulbeet.app.R
import org.soulbeet.app.nameKey
import org.soulbeet.app.transferList
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiTransferProblem

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class SearchScreenTest {
    @get:Rule val compose = createComposeRule()

    private var inset by mutableStateOf(56.dp)
    private var query by mutableStateOf("")
    private var view by mutableStateOf(SearchView.MUSIC)
    private var state by mutableStateOf(AppUiState(folder = FolderCheck.READY))
    private var mixes = emptyList<ContextualMixUi>()
    private val opened = mutableListOf<String>()
    private val tidal = catalogSong("Tidal Memory")
    private val list
        get() = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange))
    private val field get() = compose.onNode(hasSetTextAction())

    private val actions = CatalogActions(
        pressSong = { opened += "press ${it.title}" },
        pressAlbum = { opened += "press ${it.title}" },
        getSong = { song, play -> opened += "${if (play) "play" else "get"} ${song.title}" },
        getAlbum = { opened += "get ${it.title}" },
        chooseSong = { opened += "sources ${it.title}" },
        chooseAlbum = { opened += "sources ${it.title}" },
        openSong = { opened += "song ${it.title}" },
        openAlbum = { opened += "album ${it.title}" },
        openArtist = { opened += "artist ${it.name}" },
        checkFolder = { opened += "check" },
        openFolderSettings = { opened += "settings" },
    )

    private fun show(height: Dp = 788.dp) {
        compose.setContent {
            SoulbeetTheme {
                Column {
                    SearchTopBar(
                        query = query,
                        offlineOnly = state.config.offlineOnly,
                        busy = state.catalog.isRunning,
                        onQueryChange = { query = it },
                        onSubmit = { opened += "submit $it" },
                        view = view,
                        onView = { view = it },
                    ) {
                        SearchMore(
                            offline = state.offlineShown, unreadNotifications = 2, activeTransfers = 0,
                            needsAttentionTransfers = 1, showConnectAction = true, isRemoteControlling = false,
                            onOpenConnect = { opened += "devices" }, onOpenNotifications = { opened += "notifications" },
                            onOpenTransfers = { opened += "transfers" }, onGoOnline = { opened += "offline" },
                            onOpenSettings = { opened += "app settings" },
                        )
                    }
                    val place = rememberSearchList(query)
                    if (view == SearchView.MUSIC) SearchScreen(
                        list = place,
                        state = state.copy(searchQuery = query, contextualMixes = mixes),
                        artAuthority = "test",
                        bottomContentPadding = PaddingValues(bottom = inset),
                        onSubmitQuery = {}, onClearRecents = {}, onSelectFilter = { state = state.copy(searchFilter = it) },
                        onPlayTrack = { opened += "library ${it.title}" },
                        onPressTrack = { opened += "press ${it.title}" },
                        onAddToPlaylist = {}, onShareTrack = {},
                        onOpenAlbum = {}, onOpenArtist = {}, onOpenPlaylist = {},
                        catalog = actions,
                        onSearchDeepCatalog = { opened += "musicbrainz" },
                        noticeActions = CatalogNoticeActions({}, {}, {}, {}, {}, {}),
                        onOpenMix = { opened += "open ${it.slug}" },
                        onPlayMix = { opened += "play ${it.slug}" },
                        modifier = Modifier.height(height),
                    )
                }
            }
        }
    }

    private fun askedFor(plays: Boolean = false) =
        TrackAcquireState.InFlight(jobId = "j-1", artist = tidal.artist, title = tidal.title, plays = (1L to null).takeIf { plays })

    private fun words(tag: String) = RuntimeEnvironment.getApplication()
        .createConfigurationContext(Configuration().apply { setLocale(Locale.forLanguageTag(tag)) })

    private fun found(
        local: List<FfiTrack> = emptyList(),
        songs: List<FfiOnlineTrackMatch> = listOf(tidal, catalogSong("Rust and Salt")),
    ) = FfiSearchResults(
        query = "tidal", offlineOnly = false, elapsedMs = 4uL,
        localTracks = local, localAlbums = emptyList(), localArtists = emptyList(),
        onlineTracks = songs, onlineAlbums = listOf(catalogAlbum("Driftwood Codes")),
        onlineArtists = listOf(catalogArtist("Static Harbor")), remoteProvider = MUSICBRAINZ, remoteFallbackUsed = false,
    )

    private fun SemanticsNodeInteraction.box(): Rect = fetchSemanticsNode().boundsInRoot

    private fun more() = compose.onNodeWithContentDescription("More: ", substring = true)

    private fun tab(name: String) = compose.onNode(hasText(name) and isSelectable())

    private fun px(dp: Dp) = with(compose.density) { dp.toPx() }

    private fun cloud(title: String = "Tidal Memory") = compose.onNodeWithContentDescription("Download and play $title")

    @Test
    fun theHeadIsOneLineAndNothingInItMoves() {
        show()
        val places = { listOf(field.box(), more().box(), tab("Tracks").box()) }
        val before = places()
        assertEquals("one line", before[0].center.y, before[1].center.y, 1f)
        assertEquals(px(54.dp), before[0].left, 1f)
        // 4 before the button of the dots, which reaches to the edge of the screen.
        assertEquals(px(338.dp), before[0].right, 1f)
        assertEquals(px(390.dp), before[1].right, 1f)

        field.performClick().assertIsFocused().performTextInput("tidal")
        state = state.copy(catalog = CatalogSearch().begin(CatalogAsk("tidal")))
        compose.waitForIdle()
        assertEquals("while it searches", before, places())
        compose.saveScreen("search-searching")
        state = state.copy(catalog = CatalogSearch(ask = CatalogAsk("tidal")), searchResults = found())
        compose.waitForIdle()
        assertEquals("with the songs", before, places())
        compose.saveScreen("search-catalog")
        field.performImeAction()
        assertEquals(listOf("submit tidal"), opened)
        compose.onNodeWithContentDescription("Clear search").performClick()
        assertEquals("", query)
        assertEquals("after Clear", before, places())
        field.assertIsFocused()
    }

    @Test
    fun theChoiceOfTheViewMovesNothingAndTakesNoFocus() {
        show()
        fun choice(name: String) = compose.onNode(hasText(name) and isSelectable())
        choice("Music").assertIsSelected()
        val places = { listOf(field.box(), choice("Music").box(), choice("Sources").box()) }
        val before = places()
        assertEquals("as wide as each other", before[1].width, before[2].width, 1f)
        assertTrue("below the field", before[1].top >= before[0].bottom)
        choice("Sources").performClick().assertIsSelected()
        assertEquals(before, places())
        field.assertIsNotFocused()
        assertEquals("nothing is searched for", emptyList<String>(), opened)
    }

    @Test
    fun thePageIsWhereItWasAfterSourcesAndAtTheTopForOtherWords() {
        query = "tidal"
        state = state.copy(searchResults = found(songs = List(30) { catalogSong("Tidal Memory $it") }))
        show(height = 500.dp)
        list.performScrollToNode(hasText("Tidal Memory 20"))
        val row = compose.onNodeWithText("Tidal Memory 20")
        val before = row.box()
        compose.onNode(hasText("Sources") and isSelectable()).performClick()
        row.assertDoesNotExist()
        compose.onNode(hasText("Music") and isSelectable()).performClick()
        assertEquals(before, row.box())
        query = "tida"
        state = state.copy(searchResults = found().copy(query = "tida"))
        tab("All").assertIsDisplayed()
        compose.onNodeWithText("Tidal Memory").assertIsDisplayed()
    }

    @Test
    fun theDotsHoldWhatTheOtherTabsShowAtTheTop() {
        show()
        for (entry in listOf("Transfers", "Notifications", "Devices", "Settings")) {
            more().performClick()
            if (entry == "Transfers") compose.saveScreen("search-more")
            compose.onNodeWithText(entry).performClick()
        }
        assertEquals(listOf("transfers", "notifications", "devices", "app settings"), opened)
        more().performClick()
        compose.onNodeWithText("Go online").assertDoesNotExist()
        state = state.copy(config = PersistedAppConfig(offlineOnly = true))
        compose.onNodeWithText("Go online").performClick()
        assertEquals("offline", opened.last())
    }

    @Test
    fun onlyTheCloudOfARowDownloadsAndADoubleTapIsOnePress() {
        query = "tidal"
        state = state.copy(searchResults = found())
        show()
        compose.onNodeWithText("Tidal Memory").performClick()
        compose.onNodeWithText("Driftwood Codes").performClick()
        assertEquals(listOf("song Tidal Memory", "album Driftwood Codes"), opened)
        opened.clear()
        cloud().performClick()
        cloud().performClick()
        assertEquals(listOf("press Tidal Memory"), opened)
        opened.clear()
        for (entry in listOf("Download & play", "Download only", "Choose a source", "See album")) {
            compose.onNodeWithContentDescription("More options for Tidal Memory").performClick()
            if (entry == "Download only") compose.saveScreen("search-options")
            compose.onAllNodes(SemanticsMatcher("entry $entry") { node ->
                node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == entry } == true &&
                    node.config.getOrNull(SemanticsActions.OnClick) != null
            })[0].performClick()
        }
        assertEquals(listOf("play Tidal Memory", "get Tidal Memory", "sources Tidal Memory", "song Tidal Memory"), opened)
    }

    @Test
    fun aRowKeepsItsPlacesWhateverItsDownloadDoes() {
        query = "tidal"
        state = state.copy(searchResults = found())
        show()
        fun set(acquire: TrackAcquireState?) {
            state = state.copy(trackAcquireStates = listOfNotNull(acquire?.let { acquireTrackKey(tidal) to it }).toMap())
            compose.waitForIdle()
        }
        val slot = cloud().box()
        val next = cloud("Rust and Salt").box()
        assertEquals("one pitch", px(64.dp), next.top - slot.top, 1f)

        val getting = askedFor()
        set(getting)
        compose.onNodeWithContentDescription("Downloading Tidal Memory").assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), opened)
        assertEquals(slot, compose.onNodeWithContentDescription("Downloading Tidal Memory").box())
        compose.onNodeWithText("Downloading…").assertExists()

        state = state.copy(transferSnapshot = transferList(requests = mapOf("j-1" to FfiStanding.Getting(42u))))
        compose.waitForIdle()
        assertEquals(slot, compose.onNodeWithContentDescription("Downloading Tidal Memory, 42%").box())
        compose.saveScreen("search-getting")

        state = state.copy(transferSnapshot = null)
        set(TrackAcquireState.Failed("Nobody shares it", getting))
        val retry = compose.onNodeWithContentDescription("Retry Tidal Memory")
        assertEquals(slot, retry.box())
        compose.onNodeWithText("Couldn’t download").assertExists()
        compose.onNodeWithText("Nobody shares it").assertDoesNotExist()
        compose.saveScreen("search-failed")

        set(TrackAcquireState.NeedsManualChoice("s", emptyList(), 0.0, 0.0, getting))
        assertEquals(slot, compose.onNodeWithContentDescription("Choose a source for Tidal Memory").box())
        compose.onNodeWithText("Choose a source").assertExists()
        compose.saveScreen("search-choose")

        set(getting)
        compose.onNodeWithContentDescription("Downloading Tidal Memory").performClick()
        set(TrackAcquireState.InLibrary("s-1"))
        val play = compose.onNodeWithContentDescription("Play Tidal Memory")
        assertEquals(slot, play.box())
        assertEquals("the rows below stay", next, cloud("Rust and Salt").box())
        play.performClick()
        assertEquals("that press was meant for what stood there", emptyList<String>(), opened)
        // Taking a picture moves the clock by seconds, so it comes after the press that is too early.
        compose.saveScreen("search-ready")
        ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        play.performClick()
        assertEquals(listOf("press Tidal Memory"), opened)
    }

    @Test
    fun aSongTheLibraryDoesNotShowLeadsToTransfersAndItsMenuSaysWhy() {
        query = "tidal"
        val doubt = "Couldn’t confirm. Look in Transfers"
        val missed = TrackAcquireState.NeedsAttention(askedFor())
        val whys = listOf(
            missed to "This song was imported, but it hasn’t appeared in your library.",
            TrackAcquireState.NeedsAttention(askedFor().copy(isUnconfirmed = true), doubt) to doubt,
        )
        state = state.copy(searchResults = found(), trackAcquireStates = mapOf(acquireTrackKey(tidal) to missed))
        show()
        for ((asked, why) in whys) {
            state = state.copy(trackAcquireStates = mapOf(acquireTrackKey(tidal) to asked))
            compose.waitForIdle()
            compose.onNodeWithContentDescription("Download and play Tidal Memory").assertDoesNotExist()
            compose.onNodeWithContentDescription("View transfer: Tidal Memory").assertExists()
            compose.onNodeWithContentDescription("More options for Tidal Memory").performClick()
            compose.onNodeWithText(why).assertIsDisplayed()
            compose.onNodeWithText("View transfer").performClick()
            compose.waitForIdle()
        }
    }

    @Test
    fun theMenuNamesItsSongAndSaysWhyItDidNotCome() {
        query = "tidal"
        val failed = TrackAcquireState.Failed("Nobody shares it", askedFor())
        state = state.copy(searchResults = found(), trackAcquireStates = mapOf(acquireTrackKey(tidal) to failed))
        show()
        val names = compose.onAllNodesWithText("Tidal Memory").fetchSemanticsNodes().size
        compose.onNodeWithContentDescription("More options for Tidal Memory").performClick()
        compose.onAllNodesWithText("Tidal Memory").assertCountEquals(names + 1)
        compose.onNodeWithText("Nobody shares it").assertIsDisplayed()
        compose.onNodeWithText("View transfer").assertDoesNotExist()
        compose.saveScreen("search-options-failed")
        state = state.copy(
            transferSnapshot = transferList(requests = mapOf("j-1" to FfiStanding.Failed(FfiTransferProblem.SOURCE_OFFLINE))),
        )
        compose.onNodeWithText("View transfer").assertIsDisplayed()
    }

    @Test
    fun anAlbumThatIsAlreadyOnItsWayTakesNoPress() {
        query = "tidal"
        val coming = mapOf(nameKey("Static Harbor", "Driftwood Codes") to FfiStanding.Getting(30u))
        state = state.copy(searchResults = found(), transferSnapshot = transferList(albums = coming))
        show()
        val slot = compose.onNodeWithContentDescription("Downloading Driftwood Codes, 30%").assertIsNotEnabled()
        slot.performClick()
        assertEquals(emptyList<String>(), opened)
        compose.onNodeWithContentDescription("More options for Driftwood Codes").performClick()
        compose.saveScreen("search-album-options")
        compose.onNodeWithText("Download only").assertIsNotEnabled()
        compose.onNodeWithText("Choose album edition").assertDoesNotExist()
        compose.onNodeWithText("View transfer").assertIsDisplayed()
    }

    @Test
    fun aCoverTakesThePlaceTheNoteHad() {
        query = "tidal"
        state = state.copy(searchResults = found())
        show()
        val places = { listOf(cloud().box(), compose.onNodeWithText("Tidal Memory").box()) }
        val before = places()
        state = state.copy(searchResults = found(songs = listOf(tidal.copy(coverUrl = "https://covers.invalid/7.jpg"), catalogSong("Rust and Salt"))))
        compose.waitForIdle()
        assertEquals(before, places())
    }

    @Test
    @Config(qualifiers = "en-w390dp-h2400dp-xhdpi")
    fun bothHalvesShowArtistsThenTracksThenAlbums() {
        query = "tidal"
        val own = FfiArtist(id = "a", name = "Mira Vale", albumCount = 1L, coverArtId = null, starred = false, musicbrainzId = null, updatedAt = 0L)
        val album = FfiAlbum(
            id = "al", name = "Glasshouse", artistId = "a", artistName = "Mira Vale", year = 2019L, genre = null, songCount = 9L,
            durationSecs = 0L, coverArtId = null, starred = false, createdAt = null, updatedAt = 0L,
        )
        state = state.copy(
            searchResults = found(local = listOf(owned("s-1", "Low Tide"))).copy(localArtists = listOf(own), localAlbums = listOf(album)),
        )
        show(2300.dp)
        fun tops(word: String) = compose.onAllNodes(hasText(word) and !isSelectable()).fetchSemanticsNodes().map { it.boundsInRoot.top }
        val (artists, tracks, albums) = listOf("Artists", "Tracks", "Albums").map(::tops)
        for (half in 0..1) {
            val order = listOf(artists[half], tracks[half], albums[half])
            assertEquals("half $half", order.sorted(), order)
        }
        assertTrue("the library first", albums[0] < artists[1])
        compose.saveScreen("search-order")
    }

    @Test
    fun laterPartsOfTheAnswerStandBelowAndMoveNothing() {
        query = "static harbor"
        val songs = listOf("Tidal Memory", "Rust and Salt").map { catalogSong(it) }
        val asked = CatalogSearch().begin(CatalogAsk(query))
        val none = found(songs = songs).copy(query = query, onlineAlbums = emptyList(), onlineArtists = emptyList())
        val part = asked.answered(catalogRows(songs).copy(pending = listOf(TRACKS, ALBUMS, ARTISTS)))
        state = state.copy(catalog = part, searchResults = none)
        show()
        compose.saveScreen("search-part")
        val places = { listOf("Tidal Memory", "Rust and Salt", "Catalog").map { compose.onNodeWithText(it).box() } }
        val before = places()
        val albums = List(8) { catalogAlbum("Album $it").copy(id = "$it") }
        val more = part.answered(catalogRows(songs, albums).copy(pending = listOf(TRACKS, ARTISTS)))
        state = state.copy(catalog = more, searchResults = none.copy(onlineAlbums = albums))
        compose.waitForIdle()
        assertEquals(before, places())
        list.performScrollToNode(hasText("Album 5"))
        val album = compose.onNodeWithText("Album 5").box()
        val late = songs + catalogSong("Lighthouse Arithmetic")
        state = state.copy(
            catalog = more.answered(catalogRows(late, albums, listOf(catalogArtist("Mira Vale")))),
            searchResults = none.copy(onlineTracks = late, onlineAlbums = albums, onlineArtists = listOf(catalogArtist("Mira Vale"))),
        )
        compose.waitForIdle()
        assertEquals("where the listener reads", album, compose.onNodeWithText("Album 5").box())
        list.performScrollToNode(hasText("Lighthouse Arithmetic"))
        compose.onNodeWithText("Mira Vale").assertIsDisplayed()
        compose.saveScreen("search-late")
        // Alone under its tab a kind is one list again.
        state = state.copy(searchFilter = SearchFilter.TRACKS)
        compose.waitForIdle()
        list.performScrollToNode(hasText("Tidal Memory"))
        val tops = late.map { compose.onNodeWithText(it.title).box().top }
        assertEquals(tops.sorted(), tops)
        assertEquals("one pitch", tops[1] - tops[0], tops[2] - tops[1], 1f)
    }

    @Test
    fun aKindThatTheLibraryHasLeavesNoSecondHeading() {
        query = "tidal"
        val albums = listOf("Driftwood Codes", "Glasshouse").map { catalogAlbum(it).copy(id = it) }
        val mine = found(local = listOf(owned("s-1", "Tidal Memory")), songs = listOf(tidal)).copy(onlineArtists = emptyList())
        val part = CatalogSearch().begin(CatalogAsk(query))
            .answered(catalogRows(albums = albums.take(1)).copy(pending = listOf(TRACKS, ALBUMS)))
            .answered(catalogRows(listOf(tidal), albums.take(1)).copy(pending = listOf(ALBUMS)))
        val headings = { compose.onAllNodes(hasText("Albums") and !isSelectable()).fetchSemanticsNodes().size }
        state = state.copy(
            catalog = part,
            searchResults = mine.copy(onlineAlbums = albums.take(1)),
            ownedRemoteTrackIds = mapOf(acquireTrackKey(tidal) to "s-1"),
        )
        show()
        compose.onAllNodesWithText("Tidal Memory").assertCountEquals(1)
        assertEquals(1, headings())
        state = state.copy(
            catalog = part.answered(catalogRows(listOf(tidal), albums)),
            searchResults = mine.copy(onlineAlbums = albums),
        )
        compose.waitForIdle()
        compose.onNodeWithText("Glasshouse").assertIsDisplayed()
        assertEquals("they follow albums", 1, headings())
    }

    @Test
    fun theBadgeIsGoldOnlyWhenSomethingWaitsForAnAnswer() {
        show()
        compose.onNodeWithContentDescription("More: Server transfers: 1 needing attention, Notifications: 2 unread").assertExists()
        compose.saveScreen("search-empty")
    }

    @Test
    fun withoutAFolderNothingDownloadsAndOneLinkLeadsToItsSetting() {
        query = "tidal"
        state = state.copy(searchResults = found(), folder = FolderCheck.MISSING)
        show()
        val slot = cloud().assertIsNotEnabled().box()
        cloud().performClick()
        compose.onNodeWithText("No music folder yet").assertExists()
        compose.saveScreen("search-folder-missing")
        compose.onNodeWithText("Open Settings").performClick()
        assertEquals(listOf("settings"), opened)
        state = state.copy(folder = FolderCheck.UNKNOWN)
        compose.onNodeWithText("Music folder not checked").assertExists()
        compose.saveScreen("search-folder-unknown")
        compose.onNodeWithText("Try Again").performClick()
        assertEquals(listOf("settings", "check"), opened)
        state = state.copy(folder = FolderCheck.CHECKING)
        compose.onNodeWithText("Checking…", substring = true).assertExists()
        state = state.copy(folder = FolderCheck.READY)
        compose.onNodeWithText("Download & play").assertExists()
        assertEquals("the rows stay", slot, cloud().box())
    }

    @Test
    fun offlineOnlyLeavesTheLibraryAndMovesNothingAboveIt() {
        query = "tidal"
        state = state.copy(searchResults = found(local = listOf(owned("s-1", "Tidal Memory"))), offlineTrackIds = setOf("s-1"))
        show()
        val heading = compose.onNodeWithText("In your library")
        val before = listOf(field.box(), heading.box())
        compose.onNodeWithText("Catalog").assertExists()
        state = state.copy(config = PersistedAppConfig(offlineOnly = true))
        compose.waitForIdle()
        assertEquals(before, listOf(field.box(), heading.box()))
        compose.onNodeWithText("Offline only").assertExists()
        compose.onNodeWithText("Catalog").assertDoesNotExist()
        compose.onNodeWithText("Rust and Salt").assertDoesNotExist()
        compose.saveScreen("search-offline")
        compose.onNodeWithContentDescription("Play Tidal Memory").performClick()
        assertEquals(listOf("press Tidal Memory"), opened)
    }

    @Test
    fun aSongOfTheLibraryPlaysFromTheSameSlot() {
        query = "tidal"
        state = state.copy(searchResults = found(local = listOf(owned("s-1", "Low Tide"))))
        show()
        val play = compose.onNodeWithContentDescription("Play Low Tide")
        assertEquals("the triangle stands over the clouds", cloud().box().left, play.box().left, 1f)
        compose.saveScreen("search-mixed")
        play.performClick()
        compose.onNodeWithText("Low Tide").performClick()
        assertEquals(listOf("press Low Tide", "library Low Tide"), opened)
    }

    @Test
    fun aSongOfTheLibraryHasOneButtonInBothParts() {
        query = "tidal"
        state = state.copy(
            searchResults = found(local = listOf(owned("s-1", "Low Tide"))),
            ownedRemoteTrackIds = mapOf(acquireTrackKey(tidal) to "s-2"),
        )
        show()
        /** The inside of the disc. What is around it belongs to the row. */
        fun disc(name: String): List<Int> {
            val pixels = compose.draw(compose.onNodeWithContentDescription(name))
            val inside = (pixels.width / 3) until (pixels.width * 2 / 3)
            return inside.flatMap { y -> inside.map { x -> pixels.getPixel(x, y) } }
        }
        /** Two rows can stand half a pixel apart, which only the edges of the triangle show. */
        fun assertSame(state: String, one: List<Int>, other: List<Int>) =
            assertEquals(state, 0.0, one.indices.map { abs(Color.green(one[it]) - Color.green(other[it])) }.average(), 8.0)
        val quiet = disc("Play Low Tide")
        assertSame("at rest", quiet, disc("Play Tidal Memory"))
        compose.saveScreen("search-owned")

        fun plays(id: String, isPlaying: Boolean) {
            state = state.copy(playback = state.playback.copy(currentTrackId = id, isPlaying = isPlaying, playWhenReady = isPlaying))
            compose.waitForIdle()
        }
        plays("s-1", isPlaying = true)
        val pause = disc("Pause · Low Tide")
        assertTrue("another look while it plays", Color.green(pause.first()) - Color.green(quiet.first()) > 150)
        assertSame("only one plays", quiet, disc("Play Tidal Memory"))
        plays("s-2", isPlaying = true)
        assertSame("while it plays", pause, disc("Pause · Tidal Memory"))
        compose.onNodeWithContentDescription("Pause · Tidal Memory").performClick()
        assertEquals(listOf("press Tidal Memory"), opened)
        plays("s-2", isPlaying = false)
        assertSame("paused", quiet, disc("Play Tidal Memory"))
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aLongTitleIsWholeAtTheSmallestWidth() {
        val long = "The Lighthouse Keeper’s Daughter Counts the Ships"
        query = "light"
        state = state.copy(searchResults = found(songs = listOf(catalogSong(long))).copy(query = "light"))
        show(584.dp)
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(long, useUnmergedTree = true)
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        val title = layouts.single()
        assertTrue("${title.lineCount} lines", title.lineCount in 2..3 && !title.hasVisualOverflow)
        compose.saveScreen("search-320")
    }

    /** The row, its menu and what a missing folder says, with the longest words. */
    private fun fitsAtTheSmallestWidth(tag: String) {
        val app = words(tag)
        query = "tidal"
        val failed = TrackAcquireState.Failed(app.getString(R.string.downloads_problem_source_offline), askedFor())
        state = state.copy(searchResults = found(), trackAcquireStates = mapOf(acquireTrackKey(tidal) to failed))
        show(584.dp)
        compose.saveScreen("search-320-$tag")
        theSecondLineIsWholeInEveryState(app, failed)
        val retry = app.getString(R.string.search_retry_named, tidal.title)
        list.performScrollToNode(hasContentDescription(retry))
        val button = compose.onNodeWithContentDescription(retry).assertIsDisplayed().box()
        assertTrue("$button", button.right <= px(320.dp))
        compose.onNodeWithContentDescription(app.getString(R.string.android_common_more_options_item_cd, tidal.title)).performClick()
        compose.onNodeWithText(app.getString(R.string.downloads_problem_source_offline)).assertIsDisplayed()
        compose.onNodeWithText(app.getString(R.string.search_pick_a_source)).assertIsDisplayed()
        compose.saveScreen("search-320-$tag-options")
        compose.onNodeWithText(app.getString(R.string.search_pick_a_source)).performClick()
        assertEquals(listOf("sources Tidal Memory"), opened)
        state = state.copy(folder = FolderCheck.MISSING, trackAcquireStates = emptyMap())
        val settings = app.getString(R.string.search_open_settings)
        list.performScrollToNode(hasText(settings))
        compose.saveScreen("search-320-$tag-folder")
        // The words, because the button may reach further than they do.
        val words = compose.onNodeWithText(settings, useUnmergedTree = true).box()
        assertTrue("$words", words.left >= px(16.dp) && words.right <= px(304.dp) + 1f)
        compose.onNodeWithText(settings).performClick()
        assertEquals("settings", opened.last())
    }

    /** The row says each thing whole and is as high whatever it says. Leaves it failed. */
    private fun theSecondLineIsWholeInEveryState(app: Context, failed: TrackAcquireState.Failed) {
        val choose = TrackAcquireState.NeedsManualChoice("s-1", emptyList(), 0.0, 1.0, askedFor())
        val states = listOf(
            app.getString(R.string.search_download_failed) to failed,
            app.getString(R.string.search_pick_a_source) to choose,
            app.getString(R.string.search_desktop_downloading) to askedFor(),
            tidal.artist to null,
        )
        val heights = states.map { (line, asked) ->
            state = state.copy(trackAcquireStates = listOfNotNull(asked?.let { acquireTrackKey(tidal) to it }).toMap())
            compose.waitForIdle()
            list.performScrollToNode(hasText(tidal.title))
            val words = hasText(line) and hasAnySibling(hasText(tidal.title))
            assertWhole(compose.onNode(words, useUnmergedTree = true), line)
            compose.onNodeWithText(tidal.title).box().height
        }
        assertEquals("$heights", 1, heights.distinct().size)
        state = state.copy(trackAcquireStates = mapOf(acquireTrackKey(tidal) to failed))
        compose.waitForIdle()
    }

    private fun assertWhole(node: SemanticsNodeInteraction, text: String) {
        val layouts = mutableListOf<TextLayoutResult>()
        node.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        val shown = layouts.single()
        val lines = (0 until shown.lineCount).map { text.substring(shown.getLineStart(it), shown.getLineEnd(it)) }
        // hasVisualOverflow also says yes to a short text that did not need all the width it was offered.
        val ellipsized = (0 until shown.lineCount).any { shown.isLineEllipsized(it) }
        val wider = (0 until shown.lineCount).any { shown.getLineRight(it) > shown.size.width + 1f }
        assertTrue("$lines is cut", !ellipsized && !wider && !shown.didOverflowHeight && lines.joinToString("") == text)
        assertTrue("$lines breaks a word", lines.dropLast(1).all { it.last().isWhitespace() })
    }

    @Test @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun germanWithLargeText() = fitsAtTheSmallestWidth("de")

    @Test @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun russianWithLargeText() = fitsAtTheSmallestWidth("ru")

    private fun everythingIsInReach(name: String, height: Dp) {
        query = "tidal"
        state = state.copy(searchResults = found())
        show(height)
        compose.saveScreen(name)
        more().assertIsDisplayed()
        for (kind in listOf("All", "Tracks", "Albums", "Artists")) tab(kind).assertIsDisplayed()
        for (button in listOf("Download and play Rust and Salt", "Download Driftwood Codes")) {
            list.performScrollToNode(hasContentDescription(button))
            compose.onNodeWithContentDescription(button).assertIsDisplayed().assertHeightIsAtLeast(48.dp).performClick()
        }
        assertEquals(listOf("press Rust and Salt", "press Driftwood Codes"), opened)
    }

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun largeTextOnASmallPhone() = everythingIsInReach("search-320-large-text", 584.dp)

    @Test @Config(sdk = [34], qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun aPhoneThatWasTurned() = everythingIsInReach("search-landscape", 334.dp)

    @Test @Config(sdk = [34], qualifiers = "en-w1280dp-h800dp-land-xhdpi")
    fun tablet() = everythingIsInReach("search-tablet", 744.dp)

    private fun artistsStandOnTheMargin() {
        query = "tidal"
        state = state.copy(searchResults = found())
        show(584.dp)
        tab("Artists").performClick()
        val name = compose.onNodeWithText("Static Harbor", useUnmergedTree = true)
        val tile = compose.onNode(hasText("Static Harbor") and hasClickAction()).box()
        assertEquals(px(16.dp), tile.left, 1f)
        assertTrue("${name.box()} in $tile", name.box().left >= tile.left && name.box().right <= tile.right)
    }

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingOfAnArtistStandsLeftOfTheMargin() = artistsStandOnTheMargin()

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun nothingOfAnArtistStandsLeftOfTheMarginInLargeText() = artistsStandOnTheMargin()

    @Test
    fun theTabsShowOneKindAndSayWhichIsChosen() {
        query = "tidal"
        state = state.copy(searchResults = found())
        show()
        tab("Albums").performClick().assertIsSelected()
        compose.onNodeWithText("Tidal Memory").assertDoesNotExist()
        compose.saveScreen("search-tab-albums")
        tab("Artists").performClick().assertIsSelected()
        compose.saveScreen("search-tab-artists")
        compose.onNodeWithText("Static Harbor").assertExists()
        compose.onNodeWithText("Tidal Memory").assertDoesNotExist()
    }

    @Test
    fun theHeadStaysWithRoomAndKeepsTheFocusWhenTheKeyboardComes() {
        query = "tidal"
        state = state.copy(searchResults = found(songs = List(12) { catalogSong("Song $it") }))
        show(320.dp)
        val before = field.box()
        val tracks = tab("Tracks").box()
        list.performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, px(300.dp)) }
        assertEquals("the tabs stay", tracks, tab("Tracks").box())
        field.performClick().assertIsFocused()
        inset = 224.dp
        compose.waitForIdle()
        field.assertIsFocused().performTextInput("!")
        assertTrue(query, "!" in query)
        assertEquals(before, field.box())
    }

    private fun mix(slug: String, title: String, songs: Int) = ContextualMixUi(
        slug = slug, kind = "custom", i18nKey = "", title = title, subtitle = "", countryCode = null,
        localPct = null, ownedPct = 100, offlinePriority = false, excludeFromCoreTaste = false,
        steering = CultureSteeringOption.BALANCED, activeFrom = null, activeUntil = null, expiresAt = null,
        navidromePlaylistId = null, trackCount = songs, targetTracks = 40,
    )

    @Test
    @Config(qualifiers = "en-w390dp-h844dp-xhdpi")
    fun beforeAnyWordTheListenersMixesOpenByNameAndPlayByTheirTriangle() {
        mixes = listOf(mix("rain", "Rainy Window", 32), mix("empty", "Still Empty", 0), mix("road", "Long Way Home", 41), mix("slow", "Sunday Slow", 24), mix("kitchen", "Kitchen Dancing", 38))
        show(700.dp)
        compose.onNodeWithText("Your mixes").assertExists()
        compose.onNodeWithText("Still Empty").assertDoesNotExist()
        compose.onAllNodesWithTag("SearchMix").assertCountEquals(4)
        val rows = compose.onAllNodesWithTag("SearchMix").fetchSemanticsNodes().map { it.boundsInRoot }
        assertTrue("$rows", rows.all { it.height >= with(compose.density) { 64.dp.toPx() } })
        compose.onNodeWithText("Rainy Window").performClick()
        compose.onNodeWithContentDescription("Play Long Way Home").performClick()
        compose.runOnIdle { assertEquals(listOf("open rain", "play road"), opened) }
        assertEquals("a mood word is not something to search for", "", query)
        compose.saveScreen("search-mixes")
    }

    @Test
    fun withoutMixesNoEmptyBlockIsLeft() {
        show(700.dp)
        compose.onNodeWithText("Your mixes").assertDoesNotExist()
    }

    private fun owned(id: String, title: String) = FfiTrack(
        id = id, title = title, artistId = "a", artistName = "Mira Vale", albumId = "al",
        albumName = "Glasshouse", trackNumber = 1L, discNumber = 1L, durationSecs = 214L, year = 2019L,
        genre = null, bitRate = 1000L, suffix = "flac", contentType = "audio/flac", sizeBytes = 1L, coverArtId = null,
        path = "/music/$id.flac", starred = false, userRating = 0L, playCount = 0L, lastPlayedAt = null,
        musicbrainzId = null, isDiscovery = false, rgTrackGain = null, rgAlbumGain = null, rgTrackPeak = null,
        rgAlbumPeak = null, updatedAt = 0L,
    )
}
