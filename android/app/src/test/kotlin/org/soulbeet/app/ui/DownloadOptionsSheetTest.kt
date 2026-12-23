package org.soulbeet.app.ui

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
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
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
import org.soulbeet.app.ui.screens.DownloadOptionsSheet
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickHeading
import org.soulbeet.core.FfiPickLeftOut
import org.soulbeet.core.FfiPickMissing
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

    private val sheet: @Composable () -> Unit = {
        SoulbeetTheme {
            DownloadOptionsSheet(
                shown = shown.value,
                isHeld = isHeld.value,
                onViewTransfers = { pick.asked += "transfers" },
                onDismiss = { pick.asked += "close" },
            )
        }
    }

    private fun show(view: FfiPickView, reason: FfiManualReason? = null) {
        shown.value = shown.value.copy(of = shown.value.of.copy(reason = reason), view = view)
        compose.setContent(sheet)
        compose.focusSheet()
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
        compose.onNodeWithText("Best match").assertIsDisplayed()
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
        compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)).assert(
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
        show(
            pickView(
                cards = emptyList(), nothingFound = true, leftOut = FfiPickLeftOut.LOSSY,
                earlier = listOf(pickCard(songs = pickSongs().take(2))),
            ),
            FfiManualReason.NoConfidentMatch,
        )
        compose.saveScreen("options-nothing-found")
        compose.onNodeWithText("No results found").assertIsDisplayed()
        compose.onNodeWithText("Previous matches, not available right now").assertIsDisplayed()
        compose.onNodeWithText("Driftwood Codes").assertIsDisplayed()
        compose.onNodeWithText("Download").assertDoesNotExist()
        button("Search again").assertHeightIsAtLeast(48.dp).performClick()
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
            compose.turnPhone(sheet)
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
        turnTo(pickView(service = "archive", activeFilters = 1, cards = listOf(archiveCard)))
        compose.saveScreen("options-filtered")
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

    private fun showNotice(notice: PickNotice) {
        var isShown by mutableStateOf(true)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            SoulbeetTheme {
                Surface(color = LocalSoulbeetColors.current.surfaceLow) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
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
        compose.saveScreen("options-queued")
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
        compose.saveScreen("options-missing")
        compose.onNodeWithText("2 queued, 1 needs a source").assertExists()
        button("View transfers").performClick()
        compose.mainClock.advanceTimeByFrame()
        assertEquals(listOf("transfers"), pick.asked)
        compose.onNodeWithText("View transfers").assertDoesNotExist()
    }
}
