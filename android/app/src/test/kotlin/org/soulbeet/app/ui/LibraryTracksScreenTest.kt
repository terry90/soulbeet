package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import java.io.File
import java.util.Calendar
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.LibraryTracksQueue
import org.soulbeet.app.LibraryTracksStatus
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.SongDecision
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.libraryTracksQuery
import org.soulbeet.app.sampleTrack
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.core.FfiTrackSort

/** SOULBEET_SCREENSHOT_DIR saves every state of the Tracks section. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class LibraryTracksScreenTest {
    @get:Rule val compose = createComposeRule()

    private val songs = listOf(
        sampleTrack("kiln", "Kiln Weather", "Marrow Choir"),
        sampleTrack("moth", "Moth Lantern", "Hollow Pines"),
        sampleTrack("salt", "Saltwater Hymn", "Tidal Glass"),
        sampleTrack("wren", "Wren Electric", "Mira Vale"),
    )
    private val at1432 = Calendar.getInstance().apply { set(2026, Calendar.MARCH, 4, 14, 32) }.timeInMillis
    private val listed = AppUiState(
        isBooting = false,
        hasLoadedLibrarySnapshot = true,
        libraryCategory = LibraryCategory.TRACKS,
        libraryTracks = songs,
        libraryTracksTotal = 4,
    ).answered()

    private fun AppUiState.answered() = copy(
        libraryTracksStatus = LibraryTracksStatus(shown = libraryTracksQuery, syncedAtMs = at1432),
    )

    private fun AppUiState.pending() =
        copy(libraryTracksStatus = libraryTracksStatus.copy(loading = true, failed = false))

    private fun AppUiState.failed() =
        copy(libraryTracksStatus = libraryTracksStatus.copy(loading = false, failed = true))

    private val searching = listed.copy(libraryTrackQuery = "adagio").pending()
    private val none = listed.copy(libraryTracks = emptyList(), libraryTracksTotal = 0)
    private val more = listed.copy(libraryTracksTotal = 1444, libraryTracksHasMore = true)

    /** Every state, in the order of a visit. */
    private val states = linkedMapOf(
        "loading" to none.copy(libraryTracksStatus = LibraryTracksStatus(loading = true)),
        "listed" to listed,
        "searching" to searching,
        "sorting" to listed.copy(libraryTrackSort = FfiTrackSort.ARTIST, libraryTrackSortAsc = false).pending(),
        "clearing" to listed.copy(libraryTrackQuery = "salt").answered().copy(libraryTrackQuery = "").pending(),
        "matching" to listed.copy(libraryTrackQuery = "a").answered(),
        "search-failed" to searching.failed(),
        "search-failed-long" to listed.copy(libraryTrackQuery = "Der lange Heimweg nach Hause").failed(),
        "refresh-failed" to listed.copy(
            libraryTracksStatus = listed.libraryTracksStatus.copy(syncFailed = true),
        ),
        "refresh-failed-no-time" to listed.copy(
            libraryTracksStatus = LibraryTracksStatus(shown = listed.libraryTracksQuery, syncFailed = true),
        ),
        "preparing" to more.copy(
            libraryTracksStatus = more.libraryTracksStatus.copy(preparing = LibraryTracksQueue.SHUFFLE),
        ),
        "more" to more,
        "loading-more" to more.copy(libraryTracksStatus = more.libraryTracksStatus.copy(loadingMore = true)),
        "more-failed" to more.copy(libraryTracksStatus = more.libraryTracksStatus.copy(moreFailed = true)),
        "no-match" to none.copy(libraryTrackQuery = "adagio").answered(),
        "no-match-searching" to none.copy(libraryTrackQuery = "adagio").answered()
            .copy(libraryTrackQuery = "moth").pending(),
        "first-load-failed" to none.copy(libraryTracksStatus = LibraryTracksStatus(failed = true)),
        "first-load-again" to none.copy(libraryTracksStatus = LibraryTracksStatus(loading = true, retrying = true)),
        "empty" to none.answered(),
        "offline" to none.copy(config = none.config.copy(offlineOnly = true)).answered(),
    )

    private val state = mutableStateOf(listed)
    private val asked = mutableListOf<String>()
    private val decisions = SongDecisions { song, decision ->
        if (decision == SongDecision.FAVORITE) asked += "star ${song.trackId}"
    }
    private lateinit var root: View

    private fun open(first: AppUiState = listed) {
        state.value = first
        compose.setContent {
            SoulbeetTheme {
                root = LocalView.current
                Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                    CompositionLocalProvider(LocalSongDecisions provides decisions) { LibraryScreen(
                        state = state.value,
                        artAuthority = "org.soulbeet.app.art",
                        bottomContentPadding = PaddingValues(0.dp),
                        onSetOffline = {},
                        onSelectCategory = {},
                        onOpenPlaylist = {},
                        onOpenAlbum = {},
                        onOpenArtist = {},
                        onTogglePin = { _, _ -> },
                        onPlayQueue = { _, _, _ -> },
                        onPlayTriageCard = {},
                        onRemoveTrack = {},
                        onAddToPlaylist = { asked += "playlist ${it.id}" },
                        onShareTrack = {},
                        onCreatePlaylist = { _, _ -> },
                        onLibraryTrackQueryChange = {
                            asked += "type $it"
                            state.value = state.value.copy(libraryTrackQuery = it)
                        },
                        onSelectLibraryTrackSort = {},
                        onToggleLibraryTrackSortOrder = {},
                        onLoadMoreLibraryTracks = { asked += "more" },
                        onRetryLibraryTracks = { asked += "retry" },
                        onPlayAllLibraryTracks = { asked += "play" },
                        onSubmitLibraryTrackQuery = { asked += "submit" },
                        onPlayLibraryTrack = { asked += "song $it" },
                        onPlayShuffledLibraryTracks = { asked += "shuffle" },
                    ) }
                }
            }
        }
    }

    private fun show(next: AppUiState) {
        state.value = next
        compose.waitForIdle()
    }

    private fun save(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        compose.runOnIdle {
            val picture = Bitmap.createBitmap(root.width, root.height, Bitmap.Config.ARGB_8888)
            root.draw(Canvas(picture))
            File(dir).mkdirs()
            File(dir, "android-$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
    }

    private val SemanticsNodeInteraction.top get() = getUnclippedBoundsInRoot().top

    private fun cut(node: SemanticsNode): Boolean {
        val laidOut = mutableListOf<TextLayoutResult>()
        node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(laidOut)
        return laidOut.any { text -> (0 until text.lineCount).any(text::isLineEllipsized) }
    }

    /** Nothing above the songs ends in dots, except what the listener typed. */
    private fun assertWhole(name: String) {
        val songs = compose.onAllNodesWithText("Kiln Weather").fetchSemanticsNodes().firstOrNull()
        val texts = compose.onAllNodes(hasAnyAncestor(hasScrollToIndexAction()), useUnmergedTree = true)
            .fetchSemanticsNodes()
            .filter { songs == null || it.positionInRoot.y < songs.positionInRoot.y }
        val cut = texts.filter(::cut).mapNotNull { it.config.getOrNull(SemanticsProperties.Text)?.joinToString() }
        assertEquals(name, emptyList<String>(), cut)
    }

    @Test
    fun theFirstSongKeepsItsPlaceInEveryState() = theSongsKeepTheirPlace("390")

    @Test
    @Config(qualifiers = "en-w320dp-h844dp-xhdpi")
    fun theFirstSongKeepsItsPlaceOnASmallPhone() = theSongsKeepTheirPlace("320")

    @Test
    @Config(qualifiers = "de-w320dp-h844dp-xhdpi")
    fun theFirstSongKeepsItsPlaceInGerman() = theSongsKeepTheirPlace("320-de")

    @Test
    @Config(qualifiers = "ru-w320dp-h844dp-xhdpi")
    fun theFirstSongKeepsItsPlaceInRussian() = theSongsKeepTheirPlace("320-ru")

    @Test
    @Config(qualifiers = "en-w820dp-h1180dp-xhdpi")
    fun theFirstSongKeepsItsPlaceOnATablet() = theSongsKeepTheirPlace("tablet")

    @Test
    @Config(qualifiers = "en-w390dp-h844dp-xhdpi")
    fun theToolsStayWholeWithTextTwiceAsLarge() {
        RuntimeEnvironment.setFontScale(2f)
        open()
        for (name in listOf("listed", "searching", "search-failed", "refresh-failed", "more")) {
            show(states.getValue(name))
            save("$name-large")
            assertWhole(name)
        }
    }

    private fun theSongsKeepTheirPlace(width: String) {
        open()
        val expected = compose.onNodeWithText("Kiln Weather").top
        for ((name, next) in states) {
            show(next)
            save("$name-$width")
            assertWhole(name)
            if (next.libraryTracks.isNotEmpty()) {
                assertEquals(name, expected.value, compose.onNodeWithText("Kiln Weather").top.value, 0.5f)
            }
        }
    }

    @Test
    fun songsOfTheSearchBeforePlayNothingAndKeepTheirHearts() {
        open()
        compose.onNodeWithText("Moth Lantern").performClick()
        compose.onNodeWithText("Play All").performClick()
        compose.onNodeWithText("Shuffle").performClick()
        assertEquals(listOf("song moth", "play", "shuffle"), asked)
        asked.clear()

        // Typing holds them back by itself, before anything was asked for.
        compose.onNode(hasSetTextAction()).performTextInput("a")
        compose.onNodeWithText("Play All").assertIsNotEnabled()
        compose.onNodeWithText("Shuffle").assertIsNotEnabled()
        compose.onNodeWithText("Moth Lantern").performClick()
        assertEquals(listOf("type a"), asked)
        asked.clear()

        // The heart and the dots belong to the song, whatever the filter says.
        compose.onAllNodesWithContentDescription("Favorite")[1].performClick()
        compose.onAllNodesWithContentDescription("Track options")[1].performClick()
        compose.onNodeWithText("Add to playlist", ignoreCase = true).performClick()
        assertEquals(listOf("star moth", "playlist moth"), asked)
        asked.clear()

        show(searching.failed())
        compose.onNodeWithText("Couldn't search for “adagio”").assertExists()
        compose.onNodeWithText("Play All").assertIsNotEnabled()
        compose.onNodeWithText("Retry").performClick()
        compose.onNodeWithContentDescription("Clear filter").performClick()
        assertEquals(listOf("retry", "type "), asked)

        show(listed)
        compose.onNodeWithText("Play All").assertIsEnabled()
    }

    @Test
    fun bothPlayButtonsWaitWhileSongsAreCollected() {
        open(states.getValue("preparing"))
        asked.clear()
        compose.onNodeWithText("Play All").assertIsNotEnabled()
        compose.onNodeWithText("Shuffle").performClick()
        assertEquals(emptyList<String>(), asked)
        show(listed)
        compose.onNodeWithText("Play All").assertIsEnabled()
    }

    @Test
    fun retryEndsWhereTheLineEnds() {
        open(states.getValue("refresh-failed"))
        // The card above keeps the room of its own one.
        val word = compose.onAllNodesWithText("Retry", useUnmergedTree = true).onLast().getUnclippedBoundsInRoot()
        assertEquals(390f - 16f, word.right.value, 0.5f)
        val button = compose.onNodeWithText("Retry").getUnclippedBoundsInRoot()
        assertEquals(48f, (button.bottom - button.top).value, 0.5f)
    }

    @Test
    fun noMatchIsReadOutOnce() {
        val live = SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)
        open(states.getValue("no-match"))
        compose.onNode(live and hasText("No tracks match “adagio”")).assertExists()
        compose.onNode(live and hasText("0 matching tracks")).assertDoesNotExist()
        show(states.getValue("matching"))
        compose.onNode(live and hasText("4 matching tracks")).assertExists()
    }

    @Test
    fun theLineSaysWhatTheListAnswers() {
        open()
        for ((name, words) in listOf(
            "listed" to "4 tracks",
            "searching" to "Searching for “adagio”…",
            "sorting" to "Sorting…",
            "clearing" to "Loading all tracks…",
            "matching" to "4 matching tracks",
            "refresh-failed" to "Couldn't refresh. Last updated 2:32\u00A0PM",
            "refresh-failed-no-time" to "Couldn't refresh",
            "no-match" to "0 matching tracks",
            "no-match-searching" to "Searching for “moth”…",
        )) {
            show(states.getValue(name))
            compose.onNodeWithText(words).assertExists(name)
        }
        show(states.getValue("search-failed-long"))
        compose.onNodeWithText("Couldn't search for “Der lange Heim…”").assertExists()
        compose.onNodeWithContentDescription("Couldn't search for “Der lange Heimweg nach Hause”").assertExists()
    }

    @Test
    fun aFailureIsNeverAnEmptyLibrary() {
        open(states.getValue("first-load-failed"))
        compose.onNodeWithText("Couldn't load your tracks").assertExists()
        assertEquals(0, compose.onAllNodesWithText("0 tracks").fetchSemanticsNodes().size)
        compose.onNodeWithText("Retry").performClick()
        assertEquals(listOf("retry"), asked)

        val place = compose.onNodeWithText("Couldn't load your tracks").top
        show(states.getValue("first-load-again"))
        assertEquals(place, compose.onNodeWithText("Couldn't load your tracks").top)
        compose.onNodeWithText("Retry").assertIsNotEnabled()
    }

    @Test
    fun noMatchHasOneButtonThatClearsTheFilter() {
        open(states.getValue("no-match"))
        compose.onNodeWithText("No tracks match “adagio”").assertExists()
        compose.onNode(hasText("Clear filter") and hasClickAction()).performClick()
        assertEquals(listOf("type "), asked)
    }

    @Test
    fun theEndOfTheListLoadsMoreOrTriesAgain() {
        open(states.getValue("more-failed"))
        compose.onNodeWithText("Retry").performClick()
        assertEquals(listOf("more"), asked)
        val button = { text: String -> compose.onNodeWithText(text).fetchSemanticsNode().boundsInRoot }
        val failed = button("Retry")
        assertEquals("48 dp", 96f, failed.height, 0f)
        show(more)
        assertEquals(failed, button("Load More Tracks (4 of 1,444)"))
        show(states.getValue("loading-more"))
        assertEquals(failed, button("Loading more..."))
        compose.onNodeWithText("Loading more...").performClick()
        assertEquals(listOf("more"), asked)
    }

    @Test
    fun theFieldKeepsItsNameAndReadsOutWhatIsTyped() {
        open(states.getValue("matching").copy(libraryTrackQuery = "moth"))
        val field = compose.onNode(hasSetTextAction()).fetchSemanticsNode()
        assertEquals("moth", field.config[SemanticsProperties.EditableText].text)
        // A description is read out instead of the typed text, a label together with it.
        assertEquals(null, field.config.getOrNull(SemanticsProperties.ContentDescription))
        val label = "Filter tracks by title, artist, or album"
        assertEquals(listOf(label), field.config[SemanticsProperties.Text].map { it.text })

        compose.runOnIdle {
            val spoken = root.accessibilityNodeProvider.createAccessibilityNodeInfo(field.id)!!
            assertEquals("moth", spoken.text.toString())
            assertEquals(null, spoken.contentDescription)
        }
        show(listed)
        assertEquals(label, compose.onNode(hasSetTextAction()).fetchSemanticsNode().config[SemanticsProperties.Text].first().text)
    }

    @Test
    fun searchOnTheKeyboardSubmits() {
        open(searching)
        compose.onNode(hasSetTextAction()).performImeAction()
        assertEquals(listOf("submit"), asked)
    }
}
