package org.soulbeet.app.ui

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult
import androidx.compose.ui.test.SemanticsMatcher.Companion.keyIsDefined
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertWidthIsEqualTo
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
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
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.DirectSearchUi
import org.soulbeet.app.FakeSourcePick
import org.soulbeet.app.SourcePickFor
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.pickCard
import org.soulbeet.app.pickSongs
import org.soulbeet.app.pickView
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DirectSearchActions
import org.soulbeet.app.ui.screens.DirectSearchPage
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiPickLeftOut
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
    private val words = mutableStateOf("static harbor")
    private val direct = mutableStateOf(
        DirectSearchUi(
            isOpen = true,
            services = listOf(
                FfiDirectService("slskd", "Soulseek", false),
                FfiDirectService("archive", "Internet Archive", false),
                FfiDirectService("airdcpp", "Direct Connect", true),
            ),
            unticked = setOf("airdcpp"),
        ),
    )
    private val shown = mutableStateOf<SourcePickUi?>(null)
    private var bar: Dp = 0.dp
    private lateinit var back: OnBackPressedDispatcher

    /** Stands for the mini player and the tabs. */
    private val front = 136.dp

    private fun show() = compose.setContent {
        SoulbeetTheme {
            back = LocalOnBackPressedDispatcherOwner.current!!.onBackPressedDispatcher
            Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                DirectSearchPage(
                    direct = direct.value,
                    words = words.value,
                    shown = shown.value,
                    held = null,
                    actions = DirectSearchActions(
                        onWords = { words.value = it },
                        onClear = {
                            did += "clear"
                            words.value = ""
                        },
                        onSearch = { did += "search ${words.value}" },
                        onScope = { direct.value = direct.value.copy(scope = it) },
                        onService = { did += it },
                        onViewTransfers = {},
                        onBack = { did += "back" },
                    ),
                    pageEnd = front,
                    takesBack = true,
                    onBarHeight = { bar = it },
                )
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

    @Test
    fun itOpensWithTheWordsAndAsksOnlyWhenTold() {
        show()
        compose.saveScreen("direct")
        compose.onNodeWithText("Direct search").assertIsFocused()
        assertEquals(emptyList<String>(), did)
        compose.onNodeWithText("Folders / Albums").assertHeightIsAtLeast(48.dp).assertIsSelected()
        button("Files / Tracks").performClick().assertIsSelected()
        button("Soulseek").assertHeightIsAtLeast(48.dp).assertIsOn()
        button("Direct Connect").assertIsOff().performClick()
        compose.onNode(hasContentDescription("Search sources") and hasClickAction()).assertHeightIsAtLeast(48.dp).performClick()
        field.performImeAction()
        compose.onNodeWithContentDescription("Clear search").performClick()
        field.assertIsFocused().performTextInput("codes")
        compose.onNodeWithContentDescription("Back").performClick()
        compose.runOnIdle { back.onBackPressed() }
        val search = "search static harbor"
        assertEquals(listOf("airdcpp", search, search, "clear", "back", "back"), did)
        assertEquals("codes", words.value)
    }

    @Test
    fun withoutWordsTheFieldIsReadyToType() {
        words.value = ""
        show()
        field.assertIsFocused()
    }

    @Test
    fun theFoundFilesStandBelowWithTheirBarAboveThePlayer() {
        show()
        compose.mainClock.autoAdvance = false
        turnTo(pickView(searching = true))
        compose.mainClock.advanceTimeBy(1_800)
        compose.saveScreen("direct-searching")
        compose.mainClock.autoAdvance = true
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
        compose.onNodeWithText("Tidal Memory").assertIsDisplayed()
    }

    @Test
    fun noAnswerIsNotTheSameAsNoResults() {
        show()
        val none = pickView(emptyList())
        for ((name, view, title) in listOf(
            Triple("too-long", none.copy(noAnswer = FfiPickNoAnswer.TIMED_OUT), "Sources took too long"),
            Triple("failed", none.copy(noAnswer = FfiPickNoAnswer.FAILED), "Couldn’t reach the sources"),
            Triple(
                "none-on", none.copy(noAnswer = FfiPickNoAnswer.NONE_ON, leftOut = FfiPickLeftOut.NONE_ON),
                "No source is switched on",
            ),
        )) {
            if (name == "none-on") direct.value = direct.value.copy(services = emptyList())
            turnTo(view)
            compose.saveScreen("direct-$name")
            compose.onNodeWithText(title).assertExists()
            compose.onNodeWithText("No results found").assertDoesNotExist()
            compose.onNodeWithText("0 sources", substring = true).assertDoesNotExist()
            button("Try again").assertHeightIsAtLeast(48.dp).performClick()
        }
        assertEquals(List(3) { "search" }, pick.asked)
        assertEquals("no bar without a source", 0.dp, bar)
        turnTo(none.copy(nothingFound = true))
        compose.saveScreen("direct-nothing")
        compose.onNodeWithText("No results found").assertExists()
    }

    @Test
    fun anotherSourceTakesThePlaceOfTheSearchAndBackLeavesItFirst() {
        show()
        turnTo(pickView(otherSource = FfiPickMissing("Rust and Salt", 1u, 2u)))
        field.assertDoesNotExist()
        compose.runOnIdle { back.onBackPressed() }
        assertEquals(listOf("leave"), pick.asked)
        assertEquals(emptyList<String>(), did)
    }

    @Test
    @Config(qualifiers = "en-w800dp-h1100dp-xhdpi")
    fun aTabletHasWordsInTheButton() {
        show()
        turnTo(pickView())
        compose.saveScreen("direct-tablet")
        val name = compose.onNodeWithText("Search sources", useUnmergedTree = true)
        name.assertDoesNotExist()
        val search = compose.onNode(hasContentDescription("Search sources") and hasClickAction()).getUnclippedBoundsInRoot()
        assertTrue("$search", search.right - search.left > 100.dp)
        assertEquals("ends with the page", 784.dp, search.right)
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h700dp-xhdpi", fontScale = 2f)
    fun largeTextWrapsAndStaysOnThePage() {
        direct.value = direct.value.copy(hasNoneTicked = true)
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
    @Config(qualifiers = "es-w320dp-h700dp-xhdpi", fontScale = 2f)
    fun largeSpanishWordsStayWhole() {
        show()
        assertScopesBreakBetweenWords()
    }

    private fun assertScopesBreakBetweenWords() {
        val scopes = compose.onAllNodes(hasAnyAncestor(isSelectable()) and keyIsDefined(GetTextLayoutResult), true)
        assertEquals(2, scopes.fetchSemanticsNodes().size)
        repeat(2) { index ->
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
    fun theButtonIsASquareOnASmallPhone() {
        show()
        compose.saveScreen("direct-320")
        compose.onNode(hasContentDescription("Search sources") and hasClickAction()).assertWidthIsEqualTo(48.dp)
        turnTo(pickView())
        compose.saveScreen("direct-320-found")
    }
}
