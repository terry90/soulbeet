package org.soulbeet.app.ui

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher.Companion.keyIsDefined
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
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
import org.soulbeet.app.DirectSearchUi
import org.soulbeet.app.FakeSourcePick
import org.soulbeet.app.R
import org.soulbeet.app.archiveCard
import org.soulbeet.app.SourcePickFor
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.pickCard
import org.soulbeet.app.pickSongs
import org.soulbeet.app.pickView
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DirectSearchActions
import org.soulbeet.app.ui.screens.DirectSearchPage
import org.soulbeet.app.ui.screens.SearchTopBar
import org.soulbeet.app.ui.screens.SearchView
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiPickMissing
import org.soulbeet.core.FfiPickNoAnswer
import org.soulbeet.core.FfiPickService
import org.soulbeet.core.FfiPickSongState
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiPickView

/** SOULBEET_SCREENSHOT_DIR saves every state of the page. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class DirectSearchPageTest {
    @get:Rule val compose = createComposeRule()

    private val did = mutableListOf<String>()
    private val pick = FakeSourcePick()
    private val direct = mutableStateOf(
        DirectSearchUi(
            isOpen = true,
            words = "static harbor",
            isSettled = true,
            services = listOf(
                FfiDirectService("slskd", "Soulseek", false),
                FfiDirectService("archive", "Internet Archive", false),
                FfiDirectService("airdcpp", "Direct Connect", true),
            ),
            unticked = setOf("airdcpp"),
        ),
    )
    private val shown = mutableStateOf<SourcePickUi?>(null)
    private val held = mutableStateOf<Int?>(null)
    private val isAdmin = mutableStateOf(false)
    private val offlineOnly = mutableStateOf(false)
    private var bar: Dp = 0.dp
    private var isTyping = false
    private lateinit var back: OnBackPressedDispatcher

    /** Stands for the mini player and the tabs. */
    private val front = 136.dp

    private fun show(byLink: Boolean = false) = compose.setContent {
        SoulbeetTheme {
            back = LocalOnBackPressedDispatcherOwner.current!!.onBackPressedDispatcher
            Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                Column {
                    SearchTopBar(
                        query = direct.value.words,
                        offlineOnly = offlineOnly.value,
                        busy = shown.value?.view?.searching == true,
                        onQueryChange = { direct.value = direct.value.copy(words = it) },
                        onSubmit = { did += "search $it" },
                        view = SearchView.SOURCES,
                        onView = { did += it.name },
                        onTyping = { isTyping = it },
                    ) { Spacer(Modifier.size(48.dp)) }
                    DirectSearchPage(
                        direct = direct.value,
                        shown = shown.value,
                        held = held.value,
                        offlineOnly = offlineOnly.value,
                        isAdmin = isAdmin.value,
                        actions = DirectSearchActions(
                            onSearch = { did += "search ${direct.value.words}" },
                            onScope = { direct.value = direct.value.copy(scope = it) },
                            onService = { did += it },
                            onViewTransfers = {},
                            onGoOnline = { did += "online" },
                            onBack = { did += "back" },
                        ),
                        pageEnd = front,
                        takesBack = true,
                        onBarHeight = { bar = it },
                        takesFocus = byLink,
                        isTyping = { isTyping },
                    )
                }
                Box(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .fillMaxWidth()
                        .height(front)
                        .background(LocalSoulbeetColors.current.surfaceHigh),
                )
            }
        }
    }

    private fun turnTo(view: FfiPickView?) {
        val of = SourcePickFor("direct 1", FfiPickTarget.Words("static harbor", FfiDirectScope.FOLDERS, emptyList()))
        compose.runOnIdle { shown.value = view?.let { SourcePickUi(of, it, pick) } }
        compose.waitForIdle()
    }

    private fun button(text: String) = compose.onNode(hasText(text) and hasClickAction())
    private val field get() = compose.onNode(hasSetTextAction())

    private val search get() = button("Search sources")
    private fun view(name: String) = compose.onNode(hasText(name) and isSelectable())

    @Test
    fun itOpensWithTheWordsAndAsksOnlyWhenTold() {
        show()
        compose.saveScreen("direct")
        view("Sources").assertHeightIsAtLeast(48.dp).assertIsSelected()
        assertEquals(emptyList<String>(), did)
        compose.onNodeWithText("Folders / Albums").assertHeightIsAtLeast(48.dp).assertIsSelected()
        button("Files / Tracks").performClick().assertIsSelected()
        button("Soulseek").assertHeightIsAtLeast(48.dp).assertIsOn()
        button("Direct Connect").assertIsOff().performClick()
        assertEquals("nothing of that sends a search", listOf("airdcpp"), did)
        search.assertHeightIsAtLeast(48.dp).performClick()
        field.performImeAction()
        compose.onNodeWithContentDescription("Clear search").performClick()
        field.assertIsFocused().performTextInput("codes")
        view("Sources").performClick()
        view("Music").performClick()
        compose.runOnIdle { back.onBackPressed() }
        val asked = "search static harbor"
        assertEquals(listOf("airdcpp", asked, asked, "MUSIC", "back"), did)
        assertEquals("codes", direct.value.words)
    }

    @Test
    fun withoutWordsTheButtonWaits() {
        direct.value = direct.value.copy(words = " ")
        show()
        search.assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), did)
    }

    @Test
    fun theFocusGoesOnToTheCardWhenALinkLedHere() {
        show(byLink = true)
        compose.onNodeWithText("Look in your sources").assertIsFocused()
    }

    @Test
    fun theFocusStaysWhenTheViewWasChosen() {
        show()
        compose.onNodeWithText("Look in your sources").assertIsNotFocused()
        field.assertIsNotFocused()
    }

    @Test
    fun offlineOnlySaysWhyAndAsksNobody() {
        offlineOnly.value = true
        held.value = R.string.modal_offline_refused
        direct.value = direct.value.copy(services = null, isSettled = false)
        show()
        compose.saveScreen("direct-offline")
        search.assertIsNotEnabled().performClick()
        compose.onNodeWithText("Offline only is on.", substring = true).assertIsDisplayed()
        view("Music").performClick()
        button("Go online").performClick()
        assertEquals(listOf("MUSIC", "online"), did)
    }

    @Test
    fun aServerWithoutSourcesSaysWhoCanSwitchOneOn() {
        direct.value = direct.value.copy(services = emptyList())
        isAdmin.value = true
        show()
        compose.saveScreen("direct-none-on")
        compose.onNodeWithText("No source is switched on").assertIsDisplayed()
        compose.onNodeWithText("Switch one on in the settings.").assertExists()
        isAdmin.value = false
        compose.onNodeWithText("An admin can switch one on in the server’s settings.").assertExists()
        search.assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), did)
    }

    @Test
    fun theFoundFilesStandBelowWithTheirBarAboveThePlayer() {
        show()
        compose.mainClock.autoAdvance = false
        turnTo(pickView(searching = true))
        compose.mainClock.advanceTimeBy(1_800)
        compose.saveScreen("direct-searching")
        compose.mainClock.autoAdvance = true
        direct.value = direct.value.copy(unticked = emptySet())
        val ticked = pickView(
            listOf(pickCard(songs = pickSongs(FfiPickSongState.TICKED), best = true)),
            unavailable = listOf(
                FfiPickService("archive", "Internet Archive", 0u), FfiPickService("airdcpp", "Direct Connect", 0u),
            ),
        )
        turnTo(ticked)
        compose.saveScreen("direct-found")
        val download = button("Download (3)").getUnclippedBoundsInRoot()
        val end = 844.dp - front
        assertEquals("above the player", end - 12.dp, download.bottom)
        assertTrue("$bar", bar >= 72.dp)
        val sources = compose.onNodeWithText("2 services are unavailable", substring = true)
        sources.performClick()
        compose.onNodeWithContentDescription("Try again: Internet Archive").performClick()
        assertEquals("only that one is asked", listOf("again archive"), pick.asked)
        compose.saveScreen("direct-unavailable")
        compose.onNodeWithText("Tidal Memory").assertExists()
    }

    @Test
    fun noAnswerIsNotTheSameAsNoResults() {
        show()
        val none = pickView(emptyList())
        for ((name, view, title) in listOf(
            Triple("too-long", none.copy(noAnswer = FfiPickNoAnswer.TIMED_OUT), "Sources took too long"),
            Triple("failed", none.copy(noAnswer = FfiPickNoAnswer.FAILED), "Couldn’t reach the sources"),
        )) {
            turnTo(view)
            compose.saveScreen("direct-$name")
            compose.onNodeWithText(title).assertExists()
            compose.onNodeWithText("No results found").assertDoesNotExist()
            compose.onNodeWithText("0 sources", substring = true).assertDoesNotExist()
            button("Try again").assertHeightIsAtLeast(48.dp).performClick()
        }
        assertEquals(List(2) { "search" }, pick.asked)
        assertEquals("no bar without a source", 0.dp, bar)
    }

    @Test
    fun nothingFoundOffersTheSameButtonAndIsHeardOnce() {
        show()
        turnTo(pickView(emptyList(), nothingFound = true))
        compose.saveScreen("direct-nothing")
        val said = compose.onAllNodes(keyIsDefined(SemanticsProperties.LiveRegion)).fetchSemanticsNodes()
            .flatMap { it.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty() }
        assertEquals(listOf("No results found"), said.filter { it.isNotEmpty() })
        button("Try again").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("search"), pick.asked)
        held.value = R.string.search_held_no_connection
        button("Try again").assertIsNotEnabled().performClick()
        compose.onNodeWithText("No connection to the server.", substring = true).assertIsDisplayed()
        compose.saveScreen("direct-held")
        assertEquals("nobody is asked while it is held", listOf("search"), pick.asked)
    }

    @Test
    fun theFocusGoesToWhatStandsThereAfterTryAgain() {
        show()
        val missed = pickView(emptyList(), noAnswer = FfiPickNoAnswer.FAILED)
        turnTo(missed)
        button("Try again").performClick()
        turnTo(missed.copy(searching = true))
        turnTo(pickView(emptyList(), nothingFound = true))
        compose.onNodeWithText("No results found").assertIsFocused()

        button("Try again").performClick()
        turnTo(pickView(emptyList(), searching = true))
        val away = pickView(unavailable = listOf(FfiPickService("archive", "Internet Archive", 0u)))
        turnTo(away)
        val count = compose.onNodeWithText("2 sources", substring = true)
        count.assertIsFocused().performClick()
        compose.onNodeWithContentDescription("Try again: Internet Archive").performClick()
        turnTo(away.copy(searching = true))
        turnTo(pickView())
        count.assertIsFocused()

        // Another search is not a press on Try again.
        field.performClick()
        turnTo(pickView(searching = true))
        turnTo(pickView())
        field.assertIsFocused()
        assertEquals(listOf("search", "search", "again archive"), pick.asked)
    }

    @Test
    fun theFieldKeepsTheFocusAndTheLettersWhileAServiceIsAskedAgain() {
        show()
        val away = pickView(unavailable = listOf(FfiPickService("archive", "Internet Archive", 0u)))
        turnTo(away)
        val count = compose.onNodeWithText("2 sources", substring = true)
        count.performClick()
        compose.onNodeWithContentDescription("Try again: Internet Archive").performClick()
        turnTo(away.copy(searching = true))
        field.assertIsNotFocused().performClick().assertIsFocused().performTextInput("codes")
        val written = direct.value.words
        assertTrue("codes" in written)
        turnTo(pickView(listOf(archiveCard), searching = true))
        field.assertIsFocused()
        turnTo(pickView())
        field.assertIsFocused()
        assertEquals(written, direct.value.words)
        count.assertIsNotFocused()
    }

    @Test
    fun nothingStandsBelowTheServicesBeforeTheyAreKnown() {
        val known = direct.value
        direct.value = known.copy(services = null, isSettled = false)
        show()
        val card = compose.onNodeWithText("Look in your sources")
        card.assertDoesNotExist()
        turnTo(pickView())
        compose.onNodeWithText("2 sources").assertDoesNotExist()
        turnTo(null)
        direct.value = known
        card.assertIsDisplayed()
        val place = card.getUnclippedBoundsInRoot()
        compose.onNodeWithText("Direct Connect searches run", substring = true).assertIsDisplayed()
        direct.value = known.copy(unticked = emptySet())
        assertEquals("a tick moves nothing", place, card.getUnclippedBoundsInRoot())
    }

    @Test
    @Config(qualifiers = "en-w390dp-h480dp-xhdpi")
    fun onALowWindowTheCountComesIntoSightAfterThePress() {
        show()
        turnTo(pickView(searching = true, cards = emptyList()))
        compose.onNodeWithText("Searching", substring = true).assertIsDisplayed()
        compose.saveScreen("direct-low-searching")
        turnTo(pickView())
        compose.onNodeWithText("2 sources").assertIsDisplayed()
    }

    @Test
    fun theButtonSaysThatItSearchesAndKeepsItsSize() {
        show()
        val button = search
        val before = button.getUnclippedBoundsInRoot()
        compose.mainClock.autoAdvance = false
        turnTo(pickView(searching = true))
        compose.mainClock.advanceTimeBy(100)
        button.assert(hasStateDescription("Loading..."))
        assertEquals(before, button.getUnclippedBoundsInRoot())
    }

    @Test
    fun theSourcesBeginTwelveBelowTheCount() = assertDistanceToTheCount()

    @Test
    @Config(qualifiers = "en-w320dp-h1400dp-xhdpi", fontScale = 2f)
    fun theSourcesBeginAsFarBelowTwoLines() = assertDistanceToTheCount()

    private fun assertDistanceToTheCount() {
        show()
        val card = pickCard(songs = pickSongs(FfiPickSongState.TICKED), best = true)
        val away = FfiPickService("archive", "Internet Archive", 0u)
        for (unavailable in listOf(emptyList(), listOf(away))) {
            turnTo(pickView(listOf(card), unavailable = unavailable))
            val words = compose.onNodeWithText("1 source", substring = true, useUnmergedTree = true).getUnclippedBoundsInRoot()
            val first = compose.onNode(hasText("Driftwood Codes", substring = true) and hasClickAction()).getUnclippedBoundsInRoot()
            assertEquals("${unavailable.size} unavailable", 12f, (first.top - words.bottom).value, 0.6f)
        }
    }

    @Test
    fun anotherSourceTakesThePlaceOfTheSearchAndBackLeavesItFirst() {
        show()
        turnTo(pickView(otherSource = FfiPickMissing("Rust and Salt", 1u, 2u)))
        search.assertDoesNotExist()
        compose.runOnIdle { back.onBackPressed() }
        assertEquals(listOf("leave"), pick.asked)
        assertEquals(emptyList<String>(), did)
    }

    @Test
    @Config(qualifiers = "en-w800dp-h1100dp-xhdpi")
    fun onATabletTheChoiceStandsBesideTheField() {
        show()
        turnTo(pickView())
        compose.saveScreen("direct-tablet")
        val words = field.getUnclippedBoundsInRoot()
        val music = view("Music").getUnclippedBoundsInRoot()
        assertTrue("$words $music", music.left >= words.right && music.top < words.bottom)
        compose.mainClock.autoAdvance = false
        turnTo(pickView(searching = true))
        compose.mainClock.advanceTimeBy(1_800)
        compose.saveScreen("direct-tablet-searching")
        assertEquals(words, field.getUnclippedBoundsInRoot())
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h700dp-xhdpi", fontScale = 2f)
    fun largeTextWrapsAndStaysOnThePage() {
        direct.value = direct.value.run { copy(hasNoneTicked = true, unticked = services!!.map { it.id }.toSet()) }
        show()
        compose.saveScreen("direct-ru-320-large")
        for (node in compose.onAllNodes(hasClickAction()).fetchSemanticsNodes()) {
            val bounds = node.boundsInRoot
            val (edge, end) = with(compose.density) { 1.dp.toPx() to 321.dp.toPx() }
            assertTrue("$bounds", bounds.left >= -edge && bounds.right <= end)
        }
        assertScopesBreakBetweenWords()
    }

    @Test
    @Config(qualifiers = "de-w320dp-h700dp-xhdpi")
    fun noWordOfTheFirstCardIsCutOnASmallPhone() {
        show()
        compose.saveScreen("direct-de-320")
        val resources = RuntimeEnvironment.getApplication().resources
        for (words in listOf(R.string.search_direct_empty_title, R.string.search_sources_ready_body)) {
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(resources.getString(words), useUnmergedTree = true)
                .performSemanticsAction(GetTextLayoutResult) { it(layouts) }
            val layout = layouts.single()
            assertFalse(layout.layoutInput.text.text, layout.didOverflowHeight)
            // A text of one line always counts as too wide here, so its lines are measured.
            val widest = (0 until layout.lineCount).maxOf(layout::getLineRight)
            assertTrue(layout.layoutInput.text.text, widest <= layout.layoutInput.constraints.maxWidth)
            assertTrue("${layout.lineCount} lines", layout.lineCount <= 3)
        }
    }

    @Test
    @Config(qualifiers = "es-w320dp-h700dp-xhdpi", fontScale = 2f)
    fun largeSpanishWordsStayWhole() {
        show()
        assertScopesBreakBetweenWords()
    }

    private fun assertScopesBreakBetweenWords() {
        val scopes = compose.onAllNodes(hasAnyAncestor(isSelectable()) and keyIsDefined(GetTextLayoutResult), true)
        assertEquals("two views and two scopes", 4, scopes.fetchSemanticsNodes().size)
        repeat(4) { index ->
            val layouts = mutableListOf<TextLayoutResult>()
            scopes[index].performSemanticsAction(GetTextLayoutResult) { it(layouts) }
            val layout = layouts.single()
            val text = layout.layoutInput.text.text
            val lines = (0 until layout.lineCount).map { text.substring(layout.getLineStart(it), layout.getLineEnd(it)) }
            assertTrue("$lines", lines.dropLast(1).all { it.endsWith(" ") })
        }
    }

    @Test
    @Config(qualifiers = "en-w320dp-h700dp-xhdpi")
    fun aSmallPhoneHasRoomForTheButtonAndTheFilters() {
        show()
        compose.saveScreen("direct-320")
        val button = search.getUnclippedBoundsInRoot()
        turnTo(pickView())
        compose.saveScreen("direct-320-found")
        assertEquals("the filters move nothing", button, search.getUnclippedBoundsInRoot())
    }
}
