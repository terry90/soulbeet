package org.soulbeet.app.ui

import android.view.WindowManager.LayoutParams
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.activity.ComponentDialog
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.KeyInjectionScope
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog
import org.soulbeet.app.FakeSourcePick
import org.soulbeet.app.PickNotice
import org.soulbeet.app.R
import org.soulbeet.app.SourcePickFor
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.allQueued
import org.soulbeet.app.archiveCard
import org.soulbeet.app.driftwoodCodes
import org.soulbeet.app.oneNotShared
import org.soulbeet.app.pickCard
import org.soulbeet.app.pickReason
import org.soulbeet.app.pickResult
import org.soulbeet.app.pickSongs
import org.soulbeet.app.pickView
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.PickNoticeCard
import org.soulbeet.app.ui.components.PickNoticeTime
import org.soulbeet.app.ui.screens.DownloadOptionsSheet
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiPickAction
import org.soulbeet.core.FfiPickAll
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickHeading
import org.soulbeet.core.FfiPickLeftOut
import org.soulbeet.core.FfiPickMissing
import org.soulbeet.core.FfiPickNoAnswer
import org.soulbeet.core.FfiPickService
import org.soulbeet.core.FfiPickSongState
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.FfiPickWhy

/** SOULBEET_SCREENSHOT_DIR saves every state of the sheet. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class DownloadOptionsSheetTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val pick = FakeSourcePick()
    private val shown = mutableStateOf(SourcePickUi(SourcePickFor("driftwood", driftwoodCodes), pickView(), pick))
    private val isHeld = mutableStateOf(false)
    private val offlineOnly = mutableStateOf(false)
    private val ticked = pickSongs(FfiPickSongState.TICKED)
    private val chosen = pickView(listOf(pickCard(songs = ticked, best = true), archiveCard))
    private val starting = chosen.copy(sending = true)
    private val otherSource = pickView(
        cards = listOf(
            pickCard(
                service = "Internet Archive", songs = pickSongs(FfiPickSongState.TICKED).subList(1, 2),
                quality = "MP3 320", bytes = 9_437_184uL, speed = null, expected = null,
            ),
        ),
        bar = FfiPickBar.Choose(1u, listOf("Internet Archive"), nameServices = false, folderMissing = false),
        otherSource = FfiPickMissing("Rust and Salt", 1u, 2u),
    )

    private fun show(view: FfiPickView, reason: FfiManualReason? = null) {
        shown.value = shown.value.copy(of = shown.value.of.copy(reason = reason), view = view)
        compose.setContent { Sheet() }
        compose.focusSheet()
    }

    @Composable
    private fun Sheet() {
        SoulbeetTheme {
            DownloadOptionsSheet(
                shown = shown.value,
                isHeld = isHeld.value,
                offlineOnly = offlineOnly.value,
                onViewTransfers = { pick.asked += "transfers" },
                onDismiss = { pick.asked += "close" },
            )
        }
    }

    private fun turnTo(view: FfiPickView) {
        compose.runOnIdle { shown.value = shown.value.copy(view = view) }
        compose.waitForIdle()
    }

    private fun button(text: String) = compose.onNode(hasText(text) and hasClickAction())

    private fun top(text: String): Dp = button(text).getUnclippedBoundsInRoot().top

    private fun assertClose(expected: Float, actual: Dp) = assertEquals(expected, actual.value, 0.6f)

    @Test
    fun songsAreTickedAndSentFromOneBar() {
        show(pickView())
        compose.saveScreen("options-opened")
        compose.onNodeWithText("2 sources").assertIsDisplayed()
        compose.onNodeWithText("Best match", substring = true).assertIsDisplayed()
        button("Download").assertIsNotEnabled()
        compose.onNodeWithText("Tidal Memory").assertIsOff().assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("Select all").performClick()
        compose.onNode(hasText("Internet Archive", substring = true) and hasClickAction()).performClick()

        turnTo(chosen)
        compose.saveScreen("options-chosen")
        compose.onNodeWithText("Rust and Salt").assertIsOn()
        button("Download (3)").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(
            listOf("song Tidal Memory", "all Soulseek", "card Internet Archive", "download"),
            pick.asked,
        )

        turnTo(starting)
        compose.saveScreen("options-starting")
        compose.onNodeWithText("Rust and Salt").assertIsNotEnabled()
        button("Starting…").performClick()
        assertEquals(4, pick.asked.size)
    }

    @Test
    fun aSongWithoutASourceKeepsItsWayOnUntilThePageCloses() {
        show(chosen)
        val place = top("Download (3)")
        turnTo(starting)
        assertEquals(place, top("Starting…"))
        turnTo(oneNotShared)
        compose.saveScreen("options-result")
        assertEquals(place, top("Choose another source"))
        compose.onNodeWithText("2 queued, 1 needs a source").assertIsDisplayed()
        compose.onNodeWithText("Not shared").assertIsDisplayed()
        compose.onNodeWithText("3 tracks").assertIsDisplayed()
        assertEquals(2, compose.onAllNodesWithText("Queued").fetchSemanticsNodes().size)
        compose.onNodeWithText("Tidal Memory").assertExists()
        compose.onNode(hasText("Tidal Memory") and hasClickAction()).assertDoesNotExist()

        compose.mainClock.advanceTimeBy(7_500)
        button("View transfers").assertIsDisplayed().performClick()
        button("Choose another source").assertIsDisplayed().performClick()
        assertEquals(listOf("transfers", "other"), pick.asked)
    }

    private val noAnswer = pickResult(
        FfiPickHeading.NOT_CONFIRMED, pickReason(FfiPickWhy.MayBeOnItsWay, title = null, songs = 3), queued = 0,
    )

    private fun turnedAway(vararg states: FfiPickSongState) =
        listOf(pickCard(songs = pickSongs(*states), best = true), archiveCard)

    @Test
    fun aBusySongIsSentAgainOnceItsTimeIsOver() {
        val cards = turnedAway(FfiPickSongState.QUEUED, FfiPickSongState.BUSY, FfiPickSongState.QUEUED)
        val busy = pickResult(
            FfiPickHeading.NOT_SENT, pickReason(FfiPickWhy.Busy, wait = 30), retry = 1, wait = 30,
        )
        show(pickView(cards, bar = busy))
        compose.saveScreen("options-busy-wait")
        button("Retry 1").assertIsNotEnabled()
        // The seconds are not read out one by one.
        val told = SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)
        compose.onNode(told and hasContentDescription("1 not sent", substring = true)).assert(
            SemanticsMatcher("does not count down") { node ->
                node.config[SemanticsProperties.ContentDescription].none { "30" in it }
            },
        )
        turnTo(pickView(cards, bar = FfiPickBar.Result(busy.result.copy(wait = null))))
        button("Retry 1").assertIsEnabled().performClick()
        assertEquals(listOf("retry"), pick.asked)
    }

    @Test
    fun songsWithTwoProblemsGetAButtonEach() {
        val both = pickResult(
            FfiPickHeading.NOT_SENT,
            pickReason(FfiPickWhy.NotShared),
            pickReason(FfiPickWhy.Busy, title = "Lighthouse Arithmetic"),
            queued = 1, retry = 1, otherSource = 1,
        )
        show(pickView(turnedAway(FfiPickSongState.QUEUED, FfiPickSongState.NOT_SHARED, FfiPickSongState.BUSY), bar = both))
        compose.saveScreen("options-two-problems")
        button("Retry 1").performClick()
        button("Choose another source").performClick()
        button("View transfers").performClick()
        assertEquals(listOf("retry", "other", "transfers"), pick.asked)
    }

    @Test
    fun anotherSourceTakesTheTitleAndGivesItBack() {
        // Rows take focus for a keyboard or a remote only.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        show(oneNotShared)
        turnTo(otherSource)
        compose.saveScreen("options-other-source")
        compose.onNodeWithText("Choose another source").assertIsDisplayed()
        compose.onNodeWithText("Download options").assertDoesNotExist()
        compose.onNodeWithText("For Rust and Salt").assertIsDisplayed()
        button("Download (1)").performClick()
        button("Cancel").performClick()
        turnTo(oneNotShared)
        assertEquals(listOf("download", "leave"), pick.asked)
        compose.onNodeWithText("Rust and Salt").assertIsFocused()

        turnTo(otherSource)
        compose.runOnIdle { (ShadowDialog.getLatestDialog() as ComponentDialog).onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
        assertEquals(listOf("download", "leave", "leave"), pick.asked)
    }

    @Test
    fun noOtherSourceStillOffersASearchAndTheWayBack() {
        show(
            otherSource.copy(
                cards = emptyList(), sources = 0u, nothingFound = true, bar = FfiPickBar.Choose(0u, emptyList(), false, false),
            ),
        )
        compose.saveScreen("options-no-other-source")
        compose.onNodeWithText("No other source has this song").assertIsDisplayed()
        button("Search again").performClick()
        button("Cancel").performClick()
        assertEquals(listOf("search", "leave"), pick.asked)
    }

    @Test
    fun theReasonStandsFirstWhenNoSourceWasChosenByItself() {
        show(pickView(), FfiManualReason.IncompleteAlbum(found = 2u, expected = 3u))
        compose.saveScreen("options-reason")
        val reason = compose.onNodeWithText("Only found 2 of 3 tracks", substring = true).getUnclippedBoundsInRoot()
        assertTrue(reason.top < compose.onNodeWithText("2 sources").getUnclippedBoundsInRoot().top)
    }

    @Test
    fun whatWasFoundBeforeStaysInSightWhenNothingIsFoundNow() {
        val nothing = pickView(
            cards = emptyList(), nothingFound = true, earlier = listOf(pickCard(songs = pickSongs().take(2))),
        )
        show(nothing, FfiManualReason.NoConfidentMatch)
        compose.saveScreen("options-nothing-found")
        turnTo(nothing.copy(leftOut = FfiPickLeftOut.LOSSY))
        compose.onNodeWithText("Your download quality choice in", substring = true).assertIsDisplayed()
        compose.onNodeWithText("No results found").assertIsDisplayed()
        compose.onNodeWithText("Previous matches, not available right now").assertIsDisplayed()
        compose.onNodeWithText("Driftwood Codes").assertIsDisplayed()
        button("Download").assertDoesNotExist()
        button("Try again").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("search"), pick.asked)
    }

    @Test
    fun servicesThatDidNotAnswerAreNotToldAsNothing() {
        val missed = pickView(emptyList(), noAnswer = FfiPickNoAnswer.TIMED_OUT)
        show(missed)
        compose.saveScreen("options-no-answer")
        compose.onNodeWithText("Sources took too long").assertIsDisplayed()
        compose.onNodeWithText("No results found").assertDoesNotExist()
        button("Try again").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("search"), pick.asked)
        // The card stays while they are asked again, and takes no second press.
        turnTo(missed.copy(searching = true))
        compose.mainClock.autoAdvance = false
        button("Try again").performClick()
        assertEquals(listOf("search"), pick.asked)
    }

    @Test
    fun aServiceThatDidNotAnswerIsAskedAgain() {
        show(pickView(unavailable = listOf(FfiPickService("qobuz", "Qobuz", 0u))))
        compose.onNodeWithText("2 sources · Qobuz is unavailable").assertHeightIsAtLeast(48.dp).performClick()
        compose.saveScreen("options-unavailable")
        compose.onNodeWithText("Qobuz · Did not answer").assertIsDisplayed()
        compose.onNodeWithContentDescription("Try again: Qobuz").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("again qobuz"), pick.asked)
    }

    @Test
    fun theButtonsWaitWhileTheConnectionIsGone() {
        isHeld.value = true
        show(chosen)
        button("Download (3)").assertIsNotEnabled()
        compose.runOnIdle { isHeld.value = false }
        button("Download (3)").assertIsEnabled()
        compose.runOnIdle { isHeld.value = true }
        button("Download (3)").assertIsNotEnabled()
        turnTo(oneNotShared)
        button("Choose another source").assertIsNotEnabled()
        button("View transfers").assertIsEnabled()
        compose.runOnIdle { isHeld.value = false }
        button("Choose another source").assertIsEnabled()
    }

    private fun assertWaitsOverATurn() {
        isHeld.value = true
        show(chosen)
        repeat(2) {
            compose.turnPhone { Sheet() }
            button("Download (3)").assertIsDisplayed().assertIsNotEnabled()
        }
        compose.runOnIdle { isHeld.value = false }
        button("Download (3)").assertIsEnabled()
        assertEquals(emptyList<String>(), pick.asked)
    }

    @Test
    fun theButtonsStillWaitWhenThePhoneIsTurned() = assertWaitsOverATurn()

    @Test
    fun theButtonsStillWaitWhenThePhoneIsTurnedWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        assertWaitsOverATurn()
    }

    @Test
    fun filtersSortAndNarrowTheSources() {
        show(pickView())
        compose.onNodeWithContentDescription("Filters").assertHeightIsAtLeast(48.dp).performClick()
        compose.saveScreen("options-filters")
        compose.onNodeWithText("Fastest").performClick()
        // All sources are counted, and the first one in sight is open.
        val inSight = pickCard(
            service = "Internet Archive", quality = "MP3 320", bytes = 29_360_128uL, speed = null, page = archiveCard.page,
        )
        turnTo(pickView(service = "archive", activeFilters = 1, cards = listOf(inSight), sources = 2))
        compose.saveScreen("options-filtered")
        compose.onNodeWithText("2 sources").assertIsDisplayed()
        compose.onNodeWithContentDescription("Filters, 1 active").performClick()
        compose.onNode(hasText("All") and hasClickAction()).performClick()
        assertEquals(listOf("sort FASTEST", "service null"), pick.asked)
    }

    @Test
    fun detailsHoldWhatTheCardLeavesOut() {
        show(pickView())
        compose.onNodeWithText("prism", substring = true).assertDoesNotExist()
        compose.onNodeWithContentDescription("Details for Driftwood Codes").performClick()
        compose.focusSheet()
        compose.saveScreen("options-details")
        compose.onNodeWithText("prism · Free slot").assertIsDisplayed()
        compose.onNodeWithText("02 Rust and Salt.flac").performScrollTo().assertIsDisplayed()
        button("Close").performClick()
        compose.onNodeWithText("prism · Free slot").assertDoesNotExist()
    }

    @Test
    fun everyPartStandsInItsPlace() {
        show(oneNotShared)
        val width = 390f
        val back = compose.onNodeWithContentDescription("Back").getUnclippedBoundsInRoot()
        assertClose(20f, back.left + (back.right - back.left - 22.dp) / 2 + 3.67.dp)
        assertClose(46f, compose.onNodeWithText("Download options").getUnclippedBoundsInRoot().left)
        assertClose(width - 20f, compose.onNodeWithContentDescription("Filters").getUnclippedBoundsInRoot().right)

        val head = compose.onNode(hasText("FLAC 16/44.1", substring = true) and hasClickAction()).getUnclippedBoundsInRoot()
        assertClose(20f, head.left)
        assertClose(width - 20f, head.right)
        val details = compose.onNodeWithContentDescription("Details for Driftwood Codes").getUnclippedBoundsInRoot()
        assertClose(width - 35f, details.right)
        val tidal = compose.onNodeWithText("Tidal Memory").getUnclippedBoundsInRoot()
        val rust = compose.onNodeWithText("Rust and Salt").getUnclippedBoundsInRoot()
        assertClose(52f, tidal.bottom - tidal.top)
        assertClose(52f, rust.top - tidal.top)
        assertClose(width - 35f, tidal.right)

        val main = button("Choose another source").getUnclippedBoundsInRoot()
        val transfers = button("View transfers").getUnclippedBoundsInRoot()
        assertClose(20f, main.left)
        assertClose(48f, main.bottom - main.top)
        assertClose(16f, transfers.left - main.right)
        assertClose(width - 20f, transfers.right)
    }

    @Test
    fun largeTextKeepsEveryButtonInReach() {
        RuntimeEnvironment.setFontScale(1.6f)
        show(oneNotShared)
        compose.saveScreen("options-large-text")
        for (label in listOf("Choose another source", "View transfers")) {
            val bounds = button(label).assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("$label ends at ${bounds.right}", bounds.left >= 20.dp && bounds.right <= 370.5.dp)
        }
        compose.onNodeWithText("Rust and Salt").performScrollTo().assertIsDisplayed()
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun longWordsStackTheButtonsOnANarrowPhone() {
        show(chosen)
        compose.saveScreen("options-chosen-de-320")
        turnTo(oneNotShared)
        compose.saveScreen("options-result-de-320")
        val main = button("Andere Quelle wählen").assertIsDisplayed().getUnclippedBoundsInRoot()
        val transfers = compose.onNodeWithText("Transfers anzeigen").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("$transfers over $main", transfers.top >= main.bottom)
        assertClose(20f, main.left)
        assertClose(300f, main.right)
    }

    private val twoProblems = pickView(
        turnedAway(FfiPickSongState.QUEUED, FfiPickSongState.NOT_SHARED, FfiPickSongState.BUSY),
        bar = pickResult(
            FfiPickHeading.NOT_SENT,
            pickReason(FfiPickWhy.NotShared),
            pickReason(FfiPickWhy.Busy, title = "Lighthouse Arithmetic"),
            queued = 1, retry = 1, otherSource = 1,
        ),
    )

    /** With two problems, all buttons and one and a half songs are in sight, and every word can be reached. */
    private fun assertNothingIsCutOff(name: String, scale: Float, words: List<String>, lastWord: String) {
        RuntimeEnvironment.setFontScale(scale)
        show(twoProblems)
        val window = compose.onAllNodes(isRoot()).onLast().getUnclippedBoundsInRoot()
        compose.saveScreen(name)
        for (word in words) {
            val node = compose.onNode(hasText(word) and hasClickAction()).assertIsDisplayed()
            val natural = node.getUnclippedBoundsInRoot()
            assertTrue("$word ends at ${natural.bottom} of ${window.bottom}", natural.bottom <= window.bottom)
            assertTrue("$word is ${natural.bottom - natural.top} high", natural.bottom - natural.top >= 48.dp)
        }
        // The last reason can be scrolled into sight.
        compose.onNode(hasText(lastWord, substring = true) and hasClickAction().not() and hasScrollAction().not()
            and hasAnyAncestor(hasScrollAction() and hasScrollToIndexAction().not()))
            .performScrollTo().assertIsDisplayed()
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(1)
        val row = compose.onNode(hasText("Rust and Salt") and hasAnyAncestor(hasScrollToIndexAction()))
        row.performScrollTo()
        val song = row.getUnclippedBoundsInRoot()
        val list = compose.onNode(hasScrollToIndexAction()).getUnclippedBoundsInRoot()
        val inSight = (list.bottom - list.top) / (song.bottom - song.top)
        compose.saveScreen("$name-song")
        assertTrue("$inSight songs in ${list.bottom - list.top}", inSight >= 1.5f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun largeGermanTextOnASmallPhoneIsNotCutOff() = assertNothingIsCutOff(
        "options-de-320-200", 2f, listOf("Erneut senden (1)", "Andere Quelle wählen", "Transfers anzeigen"), "Lighthouse",
    )

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun largeRussianTextOnASmallPhoneIsNotCutOff() = assertNothingIsCutOff(
        "options-ru-320-200", 2f, listOf("Повторить (1)", "Выбрать другой источник", "Открыть загрузки"), "Lighthouse",
    )

    @Test
    @Config(sdk = [34], qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun aPhoneOnItsSideShowsSongsAndButtons() =
        assertNothingIsCutOff("options-land", 1f, listOf("Retry 1", "Choose another source", "View transfers"), "Lighthouse")

    @Test
    @Config(sdk = [34], qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun largeTextOnAPhoneOnItsSideIsNotCutOff() =
        assertNothingIsCutOff("options-land-200", 2f, listOf("Retry 1", "Choose another source", "View transfers"), "Lighthouse")

    @Test
    @Config(sdk = [34], qualifiers = "de-w844dp-h390dp-land-xhdpi")
    fun largeGermanTextOnAPhoneOnItsSideIsNotCutOff() = assertNothingIsCutOff(
        "options-land-de-200", 2f, listOf("Erneut senden (1)", "Andere Quelle wählen", "Transfers anzeigen"), "Lighthouse",
    )

    @Test
    @Config(sdk = [34], qualifiers = "ru-w844dp-h390dp-land-xhdpi")
    fun largeRussianTextOnAPhoneOnItsSideIsNotCutOff() = assertNothingIsCutOff(
        "options-land-ru-200", 2f, listOf("Повторить (1)", "Выбрать другой источник", "Открыть загрузки"), "Lighthouse",
    )

    @Test
    fun aButtonKeepsItsWidthWhileItWorks() {
        fun wide(text: String) = button(text).getUnclippedBoundsInRoot().run { left to right }
        show(twoProblems)
        val (retry, other) = wide("Retry 1") to wide("Choose another source")
        turnTo(twoProblems.copy(sending = true))
        compose.saveScreen("options-retry-starting")
        assertEquals(retry to other, wide("Starting…") to wide("Choose another source"))
        turnTo(otherSource)
        val (one, cancel) = wide("Download (1)") to wide("Cancel")
        turnTo(otherSource.copy(sending = true))
        assertEquals(one to cancel, wide("Starting…") to wide("Cancel"))
        // Cancel would not call back what is on its way. The arrow leaves.
        button("Cancel").assertIsNotEnabled().performTouchInput { click() }
        assertEquals(emptyList<String>(), pick.asked)
        compose.onNodeWithContentDescription("Back").performClick()
        assertEquals(listOf("leave"), pick.asked)
    }

    @Test
    fun everyPressOnTheBarIsCountedAndTheSecondOfADoubleTapDoesNothing() {
        show(oneNotShared)
        button("Choose another source").performClick()
        turnTo(otherSource)
        pick.takesPresses = false
        button("Download (1)").performClick()
        assertEquals(listOf("other"), pick.asked)
        turnTo(otherSource.copy(sending = true))
        button("Starting…").performClick()
        button("Cancel").performTouchInput { click() }
        turnTo(pickView(turnedAway(FfiPickSongState.NOT_CONFIRMED), bar = noAnswer))
        button("View transfers").performClick()
        turnTo(oneNotShared)
        button("View transfers").performClick()
        assertEquals(listOf("other"), pick.asked)
        assertEquals(
            listOf(
                FfiPickAction.OTHER_SOURCE, FfiPickAction.DOWNLOAD, FfiPickAction.DOWNLOAD, FfiPickAction.CANCEL,
                FfiPickAction.VIEW_TRANSFERS, FfiPickAction.VIEW_TRANSFERS,
            ),
            pick.presses,
        )
        pick.takesPresses = true
        button("View transfers").performClick()
        assertEquals(listOf("other", "transfers"), pick.asked)
    }

    @Test
    fun nothingMovesWhenASearchEnds() {
        val first = pickCard()
        fun songs() = compose.onNodeWithText("Tidal Memory").getUnclippedBoundsInRoot().top
        show(pickView(listOf(first), searching = true))
        compose.saveScreen("options-searching")
        compose.onNodeWithText("Searching sources…").assertIsDisplayed()
        val place = songs()
        turnTo(pickView(listOf(first.copy(best = true), archiveCard)))
        assertEquals(place, songs())
        turnTo(pickView(listOf(first), unavailable = listOf(FfiPickService("archive", "Internet Archive", 0u))))
        assertEquals(place, songs())
        turnTo(
            pickView(
                listOf(first),
                unavailable = listOf(FfiPickService("archive", "Internet Archive", 0u), FfiPickService("qobuz", "Qobuz", 0u)),
            ),
        )
        assertEquals(place, songs())
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun theFocusGoesToWhatIsNew() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        show(starting)
        turnTo(oneNotShared)
        compose.onNodeWithText("2 queued, 1 needs a source").assertIsFocused().performKeyInput { pressKey(Key.Tab) }
        button("Choose another source").assertIsFocused()
        turnTo(otherSource)
        compose.onNodeWithText("Choose another source").assertIsFocused()
        // The other source turns the song away as well.
        turnTo(otherSource.copy(sending = true))
        turnTo(oneNotShared)
        compose.onNodeWithText("2 queued, 1 needs a source").assertIsFocused()
    }

    /** With large text on a small phone, where the head scrolls with the sources. */
    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h480dp-xhdpi")
    fun anAnswerDoesNotScrollTheSources() {
        RuntimeEnvironment.setFontScale(2f)
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        show(oneNotShared)
        fun place() = compose.onNodeWithText("Rust and Salt").getUnclippedBoundsInRoot().top
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Rust and Salt"))
        val before = place()
        turnTo(otherSource)
        turnTo(otherSource.copy(sending = true))
        turnTo(oneNotShared)
        assertEquals(before, place())
        compose.onNodeWithText("2 queued, 1 needs a source").assertIsFocused()
    }

    @Test
    fun theFiltersOfThePageDoNotShowForAMissingSong() {
        show(otherSource.copy(activeFilters = 1u, service = "slskd"))
        compose.onNodeWithContentDescription("Filters, 1 active").assertDoesNotExist()
        compose.onNodeWithContentDescription("Filters").assertDoesNotExist()
    }

    @Test
    fun aServiceWithoutAnAnswerStandsBelowTheOtherSources() {
        val missing = listOf(FfiPickService("qobuz", "Qobuz", 0u))
        show(otherSource)
        val card = hasText("Internet Archive", substring = true) and hasClickAction()
        val place = compose.onNode(card).getUnclippedBoundsInRoot()
        turnTo(otherSource.copy(unavailable = missing))
        compose.saveScreen("options-other-source-unavailable")
        assertEquals(place, compose.onNode(card).getUnclippedBoundsInRoot())
        compose.onNodeWithText("1 source", substring = true).assertDoesNotExist()
        assertTrue(compose.onNodeWithText("Qobuz · Did not answer").getUnclippedBoundsInRoot().top > place.bottom)
        compose.onNodeWithContentDescription("Try again: Qobuz").performClick()
        assertEquals(listOf("again qobuz"), pick.asked)
    }

    @Test
    fun theMenuHangsBelowItsButtonAndEndsOnItsMargin() {
        show(pickView())
        val filters = compose.onNodeWithContentDescription("Filters")
        val button = filters.fetchSemanticsNode().boundsInWindow
        val below = filters.getUnclippedBoundsInRoot().run { bottom - top }
        filters.performClick()
        compose.runOnIdle {
            val menu = WindowInspector.getGlobalWindowViews().last()
            val place = menu.layoutParams as LayoutParams
            assertEquals(button.bottom + 4f * compose.density.density, place.y.toFloat(), 1f)
            assertEquals(button.right, (place.x + menu.width).toFloat(), 1f)
        }
        val sort = compose.onNodeWithText("Sort").getUnclippedBoundsInRoot()
        val counts = compose.onAllNodesWithText("1", useUnmergedTree = true)
        val count = counts.onLast().getUnclippedBoundsInRoot()
        assertClose(16f, sort.left)
        assertClose(280f - 16f, count.right)
        assertTrue(below >= 48.dp)
    }

    @Test
    fun searchAgainGivesTheFocusToTheCountAndASongKeepsItFromThenOn() {
        // A button and a song take the focus only from a keyboard.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        show(pickView())
        button("Search again").performScrollTo().requestFocus().assertIsFocused().performClick()
        assertEquals(listOf("search"), pick.asked)
        turnTo(pickView(searching = true))
        compose.onNode(hasText("Searching", substring = true) and isFocused()).assertExists()
        val song = compose.onNodeWithText("Tidal Memory")
        song.requestFocus().assertIsFocused()
        for (view in listOf(chosen.copy(searching = true), chosen)) {
            turnTo(view)
            song.assertIsFocused()
        }
    }

    @Test
    fun searchAgainStaysWhileSongsAreSent() {
        show(chosen)
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Search again"))
        button("Search again").assertIsEnabled()
        turnTo(starting)
        button("Search again").assertIsDisplayed().assertIsNotEnabled()
    }

    @Test
    fun theHeadStandsStillWhereTwoSongsFitBelowIt() {
        RuntimeEnvironment.setFontScale(2f)
        show(twoProblems)
        val back = compose.onNodeWithContentDescription("Back")
        val place = back.getUnclippedBoundsInRoot()
        val list = compose.onNode(hasScrollToIndexAction())
        list.performScrollToNode(hasText("Internet Archive", substring = true))
        compose.saveScreen("options-large-text-scrolled")
        assertEquals(place, back.assertIsDisplayed().getUnclippedBoundsInRoot())
        compose.onNodeWithText("Download options").assertIsDisplayed()
        compose.onNodeWithContentDescription("Filters").assertIsDisplayed()
        val song = compose.onNodeWithText("Rust and Salt").getUnclippedBoundsInRoot().run { bottom - top }
        assertTrue(list.getUnclippedBoundsInRoot().run { bottom - top } >= song * 2)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w640dp-h360dp-land-xhdpi")
    fun theHeadScrollsAwayAndComesBackWhereItWouldTakeTheRoom() {
        RuntimeEnvironment.setFontScale(2f)
        show(chosen)
        val back = compose.onNodeWithContentDescription("Back").assertIsDisplayed()
        val list = compose.onNode(hasScrollToIndexAction())
        list.performScrollToNode(hasText("Lighthouse Arithmetic"))
        compose.saveScreen("options-large-text-low")
        back.assertIsNotDisplayed()
        list.performScrollToIndex(0)
        back.assertIsDisplayed().performClick()
        assertEquals(listOf("close"), pick.asked)
    }

    /** Backwards from the last song and on again, in a window that is too low for a head that stands still. */
    @OptIn(ExperimentalTestApi::class)
    private fun assertTheKeyboardReachesTheHead(text: Float, view: FfiPickView = oneNotShared) {
        RuntimeEnvironment.setFontScale(text)
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        val head = listOf(R.string.search_filters, R.string.search_download_options, R.string.modal_back)
            .map(RuntimeEnvironment.getApplication()::getString)
        fun next(press: KeyInjectionScope.() -> Unit): String {
            compose.onNode(isFocused()).performKeyInput(press)
            val config = compose.onNode(isFocused()).assertIsDisplayed().fetchSemanticsNode().config
            return config.getOrNull(SemanticsProperties.ContentDescription)?.firstOrNull()
                ?: config[SemanticsProperties.Text].first().text
        }
        show(view)
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Lighthouse Arithmetic"))
        compose.onNodeWithText("Lighthouse Arithmetic").requestFocus()
        compose.onNodeWithContentDescription(head.last()).assertIsNotDisplayed()
        val path = mutableListOf<String>()
        repeat(12) {
            if (head.last() !in path) path += next { withKeyDown(Key.ShiftLeft) { pressKey(Key.Tab) } }
        }
        assertEquals("$path", head, path.takeLast(3))
        val way = mutableListOf<String>()
        repeat(12) {
            if ("Lighthouse Arithmetic" !in way) way += next { pressKey(Key.Tab) }
        }
        assertEquals("$way", "Lighthouse Arithmetic", way.last())
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theKeyboardGetsBackToTheSongsWhereOnlyTheHeadAndTheBarFit() =
        assertTheKeyboardReachesTheHead(text = 2f, twoProblems)

    @Test
    @Config(sdk = [34], qualifiers = "en-w640dp-h360dp-land-xhdpi")
    fun theKeyboardReachesTheHeadOutOfSight() = assertTheKeyboardReachesTheHead(text = 1f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w640dp-h360dp-land-xhdpi")
    fun theKeyboardReachesTheHeadOutOfSightWithLargeText() = assertTheKeyboardReachesTheHead(text = 2f)

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun aCountStaysInOnePieceBesideTheWayToTheDetails() {
        fun height() = compose.onNodeWithText("1 трек").getUnclippedBoundsInRoot().run { bottom - top }
        RuntimeEnvironment.setFontScale(2f)
        show(otherSource)
        compose.saveScreen("options-other-source-ru-320-200")
        compose.onNodeWithText("1 трек").performScrollTo().assertIsDisplayed()
        assertTrue("${height()}", height() < 48.dp)
        val details = compose.onNodeWithText("Подробности", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue("$details", details.top >= compose.onNodeWithText("1 трек").getUnclippedBoundsInRoot().bottom)
    }

    @Test
    fun theButtonsSayWhyTheyWait() {
        val gone = "No connection to the server. You can download when it is back."
        val offline = "Offline Only is on. Turn it off to download."
        show(chosen)
        compose.runOnIdle { isHeld.value = true }
        compose.onNodeWithText(gone).assertIsDisplayed()
        compose.saveScreen("options-no-connection")
        compose.runOnIdle { offlineOnly.value = true }
        compose.onNodeWithText(offline).assertIsDisplayed()
        compose.saveScreen("options-offline-only")
        turnTo(oneNotShared)
        compose.onNodeWithText("Rust and Salt is no longer shared. $offline").assertIsDisplayed()
        button("Choose another source").assertIsNotEnabled()
        turnTo(pickView(emptyList(), nothingFound = true))
        compose.onNodeWithText(offline).assertIsDisplayed()
        button("Try again").assertIsNotEnabled()
    }

    @Test
    fun aTurnedPhoneKeepsTheDetailsAndTheLostConnection() {
        val phone = StateRestorationTester(compose)
        phone.setContent { Sheet() }
        compose.focusSheet()
        compose.runOnIdle { isHeld.value = true }
        compose.onNodeWithContentDescription("Details for Driftwood Codes").performClick()
        compose.focusSheet()
        compose.onNodeWithText("prism · Free slot").assertIsDisplayed()
        phone.emulateSavedInstanceStateRestore()
        compose.focusSheet()
        compose.onNodeWithText("prism · Free slot").assertIsDisplayed()
        button("Close").performClick()
        compose.focusSheet()
        compose.onNodeWithText("No connection to the server.", substring = true).assertIsDisplayed()
    }

    @Test
    fun songsWithoutAnAnswerLeadToTransfersOnly() {
        show(pickView(turnedAway(FfiPickSongState.NOT_CONFIRMED), bar = noAnswer))
        compose.saveScreen("options-no-answer")
        compose.onNodeWithText("3 not confirmed").assertIsDisplayed()
        button("Retry 3").assertDoesNotExist()
        button("View transfers").performClick()
        assertEquals(listOf("transfers"), pick.asked)
    }

    @Test
    fun aRequestThatWasRefusedCanBeSentAgain() {
        val refused = pickResult(
            FfiPickHeading.NOTHING_QUEUED, pickReason(FfiPickWhy.Code("backend_unreachable"), title = null, songs = 3),
            queued = 0, retry = 3, transfers = false,
        )
        show(
            pickView(
                turnedAway(FfiPickSongState.NOT_SHARED),
                bar = pickResult(
                    FfiPickHeading.NOTHING_QUEUED, pickReason(FfiPickWhy.NotShared, title = null, songs = 3),
                    queued = 0, otherSource = 3, transfers = false,
                ),
            ),
        )
        compose.saveScreen("options-all-refused")
        button("Choose another source").assertIsEnabled()
        turnTo(pickView(turnedAway(FfiPickSongState.NOT_SENT), bar = refused))
        compose.onNodeWithText("Nothing was queued").assertIsDisplayed()
        button("View transfers").assertDoesNotExist()
        button("Retry 3").performClick()
        assertEquals(listOf("retry"), pick.asked)
    }

    @Test
    fun aSongThatIsAlreadyDownloadingSaysSo() {
        val states = turnedAway(FfiPickSongState.ALREADY_DOWNLOADING, FfiPickSongState.NOT_SHARED, FfiPickSongState.QUEUED)
        show(pickView(states, bar = pickResult(FfiPickHeading.NEEDS_SOURCE, pickReason(FfiPickWhy.NotShared), queued = 1, otherSource = 1)))
        compose.saveScreen("options-already-running")
        compose.onNodeWithText("Already downloading").assertIsDisplayed()
        compose.onNode(hasText("Tidal Memory") and hasClickAction()).assertDoesNotExist()
    }

    @Test
    fun aSongThatIsBeingSentSaysSoAndCannotBeTaken() {
        val songs = pickSongs(FfiPickSongState.OPEN, FfiPickSongState.SENDING, FfiPickSongState.OPEN)
        show(pickView(listOf(pickCard(songs = songs, best = true))))
        compose.saveScreen("options-sent-by-another-page")
        compose.onNodeWithText("Starting…").assertIsDisplayed()
        compose.onNode(hasText("Rust and Salt") and hasClickAction()).assertDoesNotExist()
        compose.onNode(hasText("Tidal Memory") and hasClickAction()).assertIsOff()
    }

    @Test
    fun songsFromTwoSourcesAreSentTogether() {
        val cards = listOf(
            pickCard(songs = pickSongs(FfiPickSongState.TICKED, FfiPickSongState.TICKED, FfiPickSongState.OPEN), best = true),
            archiveCard.copy(all = FfiPickAll.SOME, songs = pickSongs(FfiPickSongState.OPEN, FfiPickSongState.OPEN, FfiPickSongState.TICKED)),
        )
        val both = FfiPickBar.Choose(3u, listOf("Soulseek", "Internet Archive"), nameServices = true, folderMissing = false)
        show(pickView(cards, bar = both))
        compose.saveScreen("options-two-sources")
        compose.onNodeWithText("Soulseek, Internet Archive").assertIsDisplayed()
        button("Download (3)").assertIsEnabled()
    }

    @Test
    fun withoutAMusicFolderNothingCanBeSent() {
        show(chosen.copy(bar = FfiPickBar.Choose(3u, listOf("Soulseek"), nameServices = false, folderMissing = true)))
        compose.saveScreen("options-no-folder")
        compose.onNodeWithText("Choose a music folder in Settings > My Library before downloading.").assertIsDisplayed()
        button("Download (3)").assertIsNotEnabled()
    }

    private fun showNotice(notice: PickNotice) {
        var isShown by mutableStateOf(true)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            SoulbeetTheme {
                Surface(color = LocalSoulbeetColors.current.surfaceLow) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
                        PickNoticeTime(notice.takeIf { isShown }, onOver = { isShown = false })
                        if (isShown) {
                            PickNoticeCard(
                                notice = notice,
                                onViewTransfers = { pick.asked += "transfers" },
                                onDismiss = { isShown = false },
                                modifier = Modifier.padding(16.dp),
                            )
                        }
                    }
                }
            }
        }
        compose.mainClock.advanceTimeByFrame()
    }

    @Test
    fun aMessageOffersTransfersAndGoesByItself() {
        showNotice(PickNotice.Queued(allQueued))
        val words = compose.onNodeWithText("Queued \"Driftwood Codes\" (3 tracks) for download")
        words.assertExists()
        compose.mainClock.advanceTimeBy(6_500)
        words.assertExists()
        compose.mainClock.advanceTimeBy(1_000)
        words.assertDoesNotExist()
    }

    @Test
    fun aMessageSaysWhatIsMissing() {
        showNotice(PickNotice.Missing((oneNotShared.bar as FfiPickBar.Result).result))
        compose.onNodeWithText("2 queued, 1 needs a source").assertExists()
        button("View transfers").performClick()
        compose.mainClock.advanceTimeByFrame()
        assertEquals(listOf("transfers"), pick.asked)
        compose.onNodeWithText("View transfers").assertDoesNotExist()
    }
}
