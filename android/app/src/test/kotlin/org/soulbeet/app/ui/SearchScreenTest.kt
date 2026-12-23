package org.soulbeet.app.ui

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
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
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
import org.soulbeet.app.TrackAcquireState
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.catalogAlbum
import org.soulbeet.app.catalogArtist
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
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiTrack
import java.time.Duration

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class SearchScreenTest {
    @get:Rule val compose = createComposeRule()

    private var inset by mutableStateOf(56.dp)
    private var query by mutableStateOf("")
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
                    ) {
                        SearchMore(
                            offlineOnly = state.config.offlineOnly, unreadNotifications = 2, activeTransfers = 0,
                            needsAttentionTransfers = 1, showConnectAction = true, isRemoteControlling = false,
                            onDirectSearch = { opened += "direct" },
                            onOpenConnect = { opened += "devices" }, onOpenNotifications = { opened += "notifications" },
                            onOpenTransfers = { opened += "transfers" }, onToggleOffline = { opened += "offline" },
                            onOpenSettings = { opened += "app settings" },
                        )
                    }
                    SearchScreen(
                        state = state.copy(searchQuery = query, contextualMixes = mixes),
                        artAuthority = "test",
                        bottomContentPadding = PaddingValues(bottom = inset),
                        onSubmitQuery = {}, onClearRecents = {}, onSelectFilter = { state = state.copy(searchFilter = it) },
                        onPlayTrack = { opened += "library ${it.title}" },
                        onStarTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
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

    private fun found(
        local: List<FfiTrack> = emptyList(),
        songs: List<FfiOnlineTrackMatch> = listOf(tidal, catalogSong("Rust and Salt")),
    ) = FfiSearchResults(
        query = "tidal", offlineOnly = false, elapsedMs = 4uL,
        localTracks = local, localAlbums = emptyList(), localArtists = emptyList(),
        onlineTracks = songs, onlineAlbums = listOf(catalogAlbum("Driftwood Codes")),
        onlineArtists = listOf(catalogArtist("Static Harbor")), remoteProvider = "deezer", remoteFallbackUsed = false,
    )

    private fun SemanticsNodeInteraction.box(): Rect = fetchSemanticsNode().boundsInRoot

    private fun more() = compose.onNodeWithContentDescription("More, ", substring = true)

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
    fun theDotsHoldWhatTheOtherTabsShowAtTheTop() {
        show()
        for (entry in listOf("Direct search", "Transfers", "Notifications", "Devices", "Offline Only", "Settings")) {
            more().performClick()
            if (entry == "Transfers") compose.saveScreen("search-more")
            compose.onNodeWithText(entry).performClick()
        }
        assertEquals(listOf("direct", "transfers", "notifications", "devices", "offline", "app settings"), opened)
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

        val getting = TrackAcquireState.InFlight(stageLabel = "", artist = tidal.artist, title = tidal.title)
        set(getting)
        compose.onNodeWithContentDescription("Downloading Tidal Memory").assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), opened)
        assertEquals(slot, compose.onNodeWithContentDescription("Downloading Tidal Memory").box())
        compose.onNodeWithText("Downloading…").assertExists()

        set(getting.copy(stageLabel = "42%"))
        assertEquals(slot, compose.onNodeWithContentDescription("Downloading Tidal Memory, 42%").box())
        compose.saveScreen("search-getting")

        set(getting.failed("Nobody shares it"))
        val retry = compose.onNodeWithContentDescription("Retry: Tidal Memory")
        assertEquals(slot, retry.box())
        compose.onNodeWithText("Couldn’t download").assertExists()

        set(getting)
        compose.onNodeWithContentDescription("Downloading Tidal Memory").performClick()
        set(TrackAcquireState.InLibrary("s-1"))
        val play = compose.onNodeWithContentDescription("Play Tidal Memory")
        assertEquals(slot, play.box())
        assertEquals("the rows below stay", next, cloud("Rust and Salt").box())
        play.performClick()
        assertEquals("that press was meant for what stood there", emptyList<String>(), opened)
        ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        play.performClick()
        assertEquals(listOf("press Tidal Memory"), opened)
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
        state = state.copy(searchResults = found(local = listOf(owned("s-1", "Tidal Memory"))))
        show()
        val heading = compose.onNodeWithText("In your library")
        val before = listOf(field.box(), heading.box())
        compose.onNodeWithText("Catalog").assertExists()
        state = state.copy(config = PersistedAppConfig(offlineOnly = true))
        compose.waitForIdle()
        assertEquals(before, listOf(field.box(), heading.box()))
        compose.onNodeWithText("Offline Only").assertExists()
        compose.onNodeWithText("Catalog").assertDoesNotExist()
        compose.onNodeWithText("Rust and Salt").assertDoesNotExist()
        compose.saveScreen("search-offline")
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
        assertEquals(listOf("library Low Tide"), opened)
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

    @Test
    fun theTabsShowOneKindAndSayWhichIsChosen() {
        query = "tidal"
        state = state.copy(searchResults = found())
        show()
        tab("Artists").performClick().assertIsSelected()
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
