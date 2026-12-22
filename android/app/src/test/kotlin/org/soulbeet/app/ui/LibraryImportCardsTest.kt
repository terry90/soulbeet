package org.soulbeet.app.ui

import android.content.res.Configuration
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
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
import org.soulbeet.app.AskedOfImports
import org.soulbeet.app.data.ImportWay
import org.soulbeet.app.data.LibraryImportRefusal
import org.soulbeet.app.data.withLibraryImports
import org.soulbeet.app.edition
import org.soulbeet.app.failedSong
import org.soulbeet.app.importCard
import org.soulbeet.app.importSong
import org.soulbeet.app.libraryImports
import org.soulbeet.app.matches
import org.soulbeet.app.openSongs
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportReason
import org.soulbeet.core.FfiImportSent
import org.soulbeet.core.FfiImportStatus
import org.soulbeet.core.FfiLibraryImports
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferSnapshot

private const val NO_FIT = "That release does not fit. Choose another match."
private const val NO_ANSWER = "Could not reach the server. Check your connection."
private const val WENT_WRONG = "Something went wrong. Try again."
private const val LINK = "https://musicbrainz.org/release/0b1c"

private const val PORTRAIT = "en-w390dp-h844dp-port-xhdpi"
private const val LANDSCAPE = "en-w844dp-h390dp-land-xhdpi"

/** SOULBEET_SCREENSHOT_DIR saves the sheet. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = PORTRAIT)
class LibraryImportCardsTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val state = mutableStateOf(AppUiState())
    private val asked = mutableListOf<String>()

    private val actions = AskedOfImports(asked) { song, change ->
        val imports = state.value.libraryImports
        val draft = change(imports.drafts[song])
        if (draft != null) state.value = state.value.copy(libraryImports = imports.copy(drafts = imports.drafts + (song to draft)))
    }

    private val running = importCard(open = openSongs(FfiOpenKind.FAILED, failedSong("Greenhouse Radio"), 1, 1))

    private fun update(imports: FfiLibraryImports) {
        state.value = state.value.copy(
            showTransfersSheet = true,
            transferSnapshot = FfiTransferSnapshot(
                connected = !imports.isOffline, items = emptyList(), groups = emptyList(), history = emptyList(),
                activeCount = 0u, needsAttentionCount = 0u,
            ),
        ).withLibraryImports(imports, SystemClock.elapsedRealtime())
    }

    @Composable
    private fun Sheet() {
        SoulbeetTheme {
            TransfersSheet(
                state = state.value,
                onDismiss = {},
                onStopTransfers = {},
                onClearHistory = {},
                onDismissTransfers = {},
                onReviewDiscard = { _, _ -> asked += "discard" },
                onCheckDiscardAgain = {},
                onConfirmDiscard = {},
                onCloseDiscardReview = {},
                onFindMatches = {},
                onCloseMatchPicker = {},
                onEditMatchDraft = { _, _ -> },
                onResolveImportChoice = { _, _ -> },
                importActions = actions,
            )
        }
    }

    /** From one place in the code, or what an activity saved is not found by the next one. */
    private fun draw() {
        compose.runOnUiThread { compose.activity.setContent { Sheet() } }
        compose.focusSheet()
    }

    private fun show(imports: FfiLibraryImports) {
        // Buttons take focus for a keyboard or a remote only.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        update(imports)
        draw()
        asked.clear()
    }

    private fun becomes(imports: FfiLibraryImports) {
        compose.runOnIdle { update(imports) }
        compose.waitForIdle()
    }

    /** Android ends the activity, and a new one of the other shape shows what was kept. */
    private fun turnThereAndBack(check: () -> Unit) {
        for ((shape, orientation) in listOf(
            LANDSCAPE to Configuration.ORIENTATION_LANDSCAPE,
            PORTRAIT to Configuration.ORIENTATION_PORTRAIT,
        )) {
            RuntimeEnvironment.setQualifiers(shape)
            compose.activityRule.scenario.recreate()
            draw()
            assertEquals(orientation, compose.activity.resources.configuration.orientation)
            check()
        }
    }

    private fun askedOfTheServer() = asked.filterNot { it.startsWith("show ") }

    private fun named(name: String) = compose.onNodeWithContentDescription(name)

    private fun SemanticsNodeInteraction.at(): DpRect = getUnclippedBoundsInRoot()

    private fun menuOf(title: String) = named(menuName(title))

    @Test
    fun anImportSaysHowFarItIsAndWhatArrived() {
        show(libraryImports(importCard(skipped = 2, alreadyIndexed = 1204)))
        compose.onNodeWithText("Library imports").assertIsDisplayed()
        compose.onNodeWithText("Running · 8 of 12 processed").assertIsDisplayed()
        compose.onNodeWithText("6 imported · 2 skipped · 1,204 files already in your library").assertIsDisplayed()
        // The sheet says nothing about downloads while an import is all there is.
        compose.onNodeWithText("Transfers").assertIsDisplayed()
        named("Pause import: Incoming").performClick()
        assertEquals(listOf("PAUSE Incoming"), asked)
        compose.saveScreen("import-running")

        becomes(libraryImports(importCard(FfiImportStatus.PAUSED, asked = FfiImportControl.RESUME)))
        compose.onNodeWithText("Paused · 8 of 12 processed").assertIsDisplayed()
        named("Resume import: Incoming").assertIsNotEnabled().performClick()
        assertEquals(1, asked.size)
        compose.saveScreen("import-resuming")
    }

    @Test
    fun theSongsAreReadOnlyWhileTheCardsAreOnTheScreen() {
        show(libraryImports())
        assertEquals(emptyList<String>(), asked)
        becomes(libraryImports(running))
        assertEquals(listOf("show true"), asked)
        becomes(libraryImports(importCard(FfiImportStatus.COMPLETED)))
        assertEquals(listOf("show true", "show false"), asked)
        compose.onNodeWithText("Library imports").assertDoesNotExist()
    }

    @Test
    fun theSwitchShowsTheSongsOfOneKind() {
        show(libraryImports(running))
        named("Failed, 1, Incoming").assertIsSelected().assertHeightIsAtLeast(48.dp)
        named("Needs a match, 1, Incoming").performClick()
        assertEquals(listOf("NEEDS_MATCH Incoming"), asked)
        compose.onNodeWithText("The music service is temporarily unavailable").assertIsDisplayed()
        compose.saveScreen("import-both-kinds")
        named("Try again: Greenhouse Radio").performClick()
        assertEquals("import Greenhouse Radio ${FfiImportChoice.Auto}", asked.last())
    }

    @Test
    fun aSongIsRemovedWithoutTouchingAFileAndWithoutAQuestion() {
        show(libraryImports(running))
        menuOf("Greenhouse Radio").performClick()
        compose.onNodeWithText("Discard downloaded files…").assertDoesNotExist()
        compose.onNodeWithText("Remove from list").performClick()
        assertEquals(listOf("remove Greenhouse Radio"), asked)
    }

    @Test
    fun whatIsLeftIsCancelledOnlyAfterAQuestionWhoseFirstAnswerGoesOn() {
        show(libraryImports(importCard()))
        menuOf("Incoming").performClick()
        compose.saveScreen("import-menu")
        compose.onNodeWithText("Cancel remaining import…").performClick()
        compose.focusSheet()
        assertEquals(emptyList<String>(), asked)
        compose.onNodeWithText("Cancel remaining import from Incoming?").assertIsDisplayed()
        compose.onNodeWithText("Keep importing").assertIsFocused()
        compose.saveScreen("import-cancel-question")
        compose.onNodeWithText("Keep importing").performClick()
        assertEquals(emptyList<String>(), asked)

        becomes(libraryImports(importCard(FfiImportStatus.PAUSED)))
        menuOf("Incoming").performClick()
        compose.onNodeWithText("Cancel remaining import…").performClick()
        compose.onNodeWithText("Keep it paused").assertIsDisplayed()
        compose.onNodeWithText("Cancel remaining import").performClick()
        assertEquals(listOf("CANCEL Incoming"), asked)
    }

    @Test
    fun theDetailsHoldWhatTheCardLeavesOut() {
        show(libraryImports(importCard()))
        menuOf("Incoming").performClick()
        compose.onNodeWithText("Details").performClick()
        for (text in listOf("Tag & Organize", "1,204", "/music/Incoming", "/music/library", "import-Incoming")) {
            compose.onNodeWithText(text).assertIsDisplayed()
        }
        compose.saveScreen("import-details")
    }

    @Test
    fun oneKindIsAHeadingAndTheArrowsLeadToTheOtherSongs() {
        val album = importSong("Night Garden", FfiImportReason.REST_OF_ALBUM, files = 3)
        show(libraryImports(importCard(open = openSongs(FfiOpenKind.NEEDS_MATCH, album, needsMatch = 3))))
        compose.onNodeWithText("Needs a match").assertIsDisplayed()
        compose.onNodeWithText("Album · 3 tracks").assertIsDisplayed()
        compose.onNodeWithText("The other songs are already imported").assertIsDisplayed()
        compose.onNodeWithText("1 of 3").assertIsDisplayed()
        named("Previous song").assertIsNotEnabled().assertWidthIsAtLeast(48.dp).performClick()
        named("Next song").performClick()
        assertEquals(listOf("next"), asked)
        compose.saveScreen("import-one-kind-several")
    }

    @Test
    fun aReleaseIsChosenInTheCardAndAnAnswerStandsWhereItWasAskedFor() {
        fun card(sent: FfiImportSent? = null): FfiLibraryImports {
            val editions = matches(edition("r1"), edition("r2", disambig = "Tour CD", matched = 3))
            val album = importSong("Night Garden", files = 5, sent = sent, choices = editions)
            return libraryImports(importCard(open = openSongs(FfiOpenKind.NEEDS_MATCH, album, needsMatch = 1)))
        }
        show(card())
        named("Choose match: Night Garden").performClick()
        named("Hide matches: Night Garden").assertIsDisplayed()
        compose.onNodeWithText("Import selected edition").performScrollTo().assertIsNotEnabled()
        compose.onAllNodes(isSelectable())[1].performScrollTo().performClick()
        compose.saveScreen("import-picker")
        compose.onNodeWithText("Import selected edition").performScrollTo().performClick()
        assertEquals("import Night Garden ${FfiImportChoice.Candidate("MusicBrainz", "r2")}", asked.last())

        becomes(card(sent = FfiImportSent.IMPORT))
        compose.saveScreen("import-picker-sent")
        // It can be hidden while the server works, and nothing is sent twice.
        named("Hide matches: Night Garden").performScrollTo().performClick()
        named("Importing…: Night Garden").assertIsNotEnabled()
        becomes(card())
        named("Choose match: Night Garden").performClick()
        compose.onAllNodes(isSelectable())[1].assertIsSelected()

        compose.runOnIdle {
            actions.editMatches(importSong("Night Garden")) { it.copy(asked = ImportWay.MATCH) }
            val refusal = LibraryImportRefusal(FfiImportReason.NO_MATCH, NO_FIT)
            val imports = state.value.libraryImports
            state.value = state.value.copy(libraryImports = imports.copy(refusals = mapOf("Night Garden" to refusal)))
        }
        val import = compose.onNodeWithText("Import selected edition").performScrollTo().at()
        assertTrue(compose.onNodeWithText(NO_FIT).at().top > import.bottom)
        compose.saveScreen("import-picker-refused")
    }

    @Test
    fun whatIsChosenStaysWhileTheListIsOldAndIsNotSentThen() {
        val editions = matches(edition("r1"), edition("r2"))
        val album = importSong("Night Garden", files = 5, choices = editions)
        val card = importCard(open = openSongs(FfiOpenKind.NEEDS_MATCH, album, needsMatch = 1))
        show(libraryImports(card))
        named("Choose match: Night Garden").performClick()
        compose.onAllNodes(isSelectable())[1].performScrollTo().performClick()
        becomes(libraryImports(card, isHeld = true, isOffline = true))
        compose.onAllNodes(isSelectable())[1].assertIsSelected()
        compose.onNodeWithText("Import selected edition").performScrollTo().assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), asked)
        named("Hide matches: Night Garden").performScrollTo().performClick()
        named("Choose match: Night Garden").assertIsNotEnabled()
    }

    @Test
    fun theFocusStaysOnTheCardWhenASongIsSolved() {
        val open = openSongs(FfiOpenKind.FAILED, failedSong("Greenhouse Radio"), failed = 2)
        show(libraryImports(importCard(open = open)))
        named("Try again: Greenhouse Radio").requestFocus()
        val next = openSongs(FfiOpenKind.FAILED, failedSong("Low Water"), failed = 1)
        becomes(libraryImports(importCard(open = next, imported = 7, turn = 1)))
        named("Try again: Low Water").assertIsFocused()
        named("7 imported · Failed").assertExists()
        becomes(libraryImports(importCard(imported = 8, turn = 2)))
        compose.onNodeWithText("Incoming", substring = true).assertIsFocused()
    }

    @Test
    fun whatIsOldCanBeLookedAtButNotChanged() {
        val open = openSongs(FfiOpenKind.FAILED, failedSong("Low Water"), needsMatch = 1, failed = 2)
        show(libraryImports(importCard(open = open), isHeld = true, isOffline = true))
        compose.onNodeWithText("Last update · 8 of 12 processed").assertIsDisplayed()
        named("Pause import: Incoming").assertIsNotEnabled().performClick()
        named("Try again: Low Water").assertIsNotEnabled().performClick()
        menuOf("Low Water").performClick()
        compose.onNodeWithText("Remove from list").assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), asked)
        compose.onNodeWithText("Details").performClick()
        compose.onNodeWithText("/music/Incoming/Low Water.flac").assertIsDisplayed()
        compose.onNodeWithText("Close").performClick()
        named("Next song").performClick()
        named("Needs a match, 1, Incoming").performClick()
        assertEquals(listOf("next", "NEEDS_MATCH Incoming"), asked)
        compose.saveScreen("import-offline")
    }

    @Test
    fun aSongThatWasSentIsNotSentAgainAndKeepsItsPlace() {
        show(libraryImports(running))
        val before = named("Try again: Greenhouse Radio").at()
        val sent = failedSong("Greenhouse Radio", sent = FfiImportSent.IMPORT)
        becomes(libraryImports(importCard(open = openSongs(FfiOpenKind.FAILED, sent, 1, 1))))
        named("Importing…: Greenhouse Radio").assertIsNotEnabled().performClick()
        assertEquals(before, named("Importing…: Greenhouse Radio").at())
        compose.saveScreen("import-song-sent")
        menuOf("Greenhouse Radio").performClick()
        compose.onNodeWithText("Import with current tags").assertIsNotEnabled()
        assertEquals(emptyList<String>(), asked)
    }

    @Test
    fun aSongThatHasToWaitCountsDown() {
        val waits = failedSong("Low Water", readyInMs = 40_000uL)
        show(libraryImports(importCard(open = openSongs(FfiOpenKind.FAILED, waits, failed = 1))))
        named("Try again in 40 s: Low Water").assertIsNotEnabled().performClick()
        assertEquals(emptyList<String>(), asked)
        compose.saveScreen("import-waits")
        // The other ways to import it do not have to wait.
        menuOf("Low Water").performClick()
        compose.onNodeWithText("Choose match").performClick()
        named("Hide matches: Low Water").performClick()
        compose.onNodeWithContentDescription("Try again in", substring = true).assertIsNotEnabled()
    }

    @Test
    fun whyTheServerRefusedStandsUnderWhatWasAsked() {
        show(libraryImports(running))
        compose.runOnIdle {
            val imports = state.value.libraryImports
            state.value = state.value.copy(
                libraryImports = imports.copy(
                    refusals = mapOf(
                        "import-Incoming" to LibraryImportRefusal(FfiImportStatus.RUNNING, NO_ANSWER),
                        "Greenhouse Radio" to LibraryImportRefusal(FfiImportReason.LOOKUP_DOWN, WENT_WRONG),
                    ),
                ),
            )
        }
        assertTrue(compose.onNodeWithText(NO_ANSWER).at().bottom < named("Failed, 1, Incoming").at().top)
        assertTrue(compose.onNodeWithText(WENT_WRONG).at().top > named("Try again: Greenhouse Radio").at().bottom)
        compose.saveScreen("import-refused")
    }

    @Test
    fun aStoppedImportWithoutMatchingAsksForTags() {
        val song = importSong(
            "Untitled 07",
            FfiImportReason.MISSING_TAGS,
            main = FfiTransferAction.TRY_AGAIN,
            menu = listOf(FfiTransferAction.DETAILS, FfiTransferAction.REMOVE_FROM_LIST),
        )
        val open = openSongs(FfiOpenKind.NEEDS_MATCH, song, needsMatch = 1)
        show(libraryImports(importCard(FfiImportStatus.FAILED, open, done = 3, imported = 2, isRegisterOnly = true)))
        compose.onNodeWithText("Failed · 3 of 12 processed").assertIsDisplayed()
        compose.onNodeWithText("The import stopped").assertIsDisplayed()
        compose.onNodeWithText("Needs tags").assertIsDisplayed()
        named("Pause import: Incoming").assertDoesNotExist()
        named("Try again: Untitled 07").assertIsDisplayed()
        compose.saveScreen("import-stopped")
    }

    @Test
    fun turningThePhoneIsNotLeavingTheImports() {
        show(libraryImports(running))
        turnThereAndBack { named("Try again: Greenhouse Radio").performScrollTo().assertIsDisplayed() }
        assertEquals(listOf("show true", "show true"), asked)
    }

    private fun assertAMatchStaysOpenWhenThePhoneIsTurned(textSize: Float) {
        RuntimeEnvironment.setFontScale(textSize)
        val album = importSong("Night Garden", files = 5, choices = matches(edition("r1"), edition("r2")))
        show(libraryImports(importCard(open = openSongs(FfiOpenKind.NEEDS_MATCH, album, needsMatch = 1))))
        named("Choose match: Night Garden").performScrollTo().performClick()
        compose.onAllNodes(isSelectable())[1].performScrollTo().performClick()
        compose.onNodeWithText("Other ways to import").performScrollTo().performClick()
        compose.onNodeWithText("Use a MusicBrainz link").performScrollTo().performClick()
        named("MusicBrainz release link or ID").performScrollTo().performTextInput(LINK)
        turnThereAndBack {
            compose.onAllNodes(isSelectable())[1].assertIsSelected()
            named("MusicBrainz release link or ID").performScrollTo().assertIsDisplayed().assertTextEquals(LINK)
            compose.saveScreen("turned-match-$textSize-${compose.activity.resources.configuration.screenWidthDp}")
        }
        assertEquals(emptyList<String>(), askedOfTheServer())
    }

    @Test
    fun aMatchStaysOpenWithWhatWasTypedWhenThePhoneIsTurned() = assertAMatchStaysOpenWhenThePhoneIsTurned(1f)

    @Test
    fun aMatchStaysOpenWithWhatWasTypedInLargeTextToo() = assertAMatchStaysOpenWhenThePhoneIsTurned(2f)

    private fun assertTheQuestionStaysOpenWhenThePhoneIsTurned(textSize: Float) {
        RuntimeEnvironment.setFontScale(textSize)
        show(libraryImports(importCard()))
        menuOf("Incoming").performClick()
        compose.onNodeWithText("Cancel remaining import…").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Keep importing").assertIsFocused()
        turnThereAndBack {
            compose.saveScreen("turned-question-$textSize-${compose.activity.resources.configuration.screenWidthDp}")
            compose.onNodeWithText("Cancel remaining import from Incoming?").assertIsDisplayed()
            compose.onNodeWithText("Cancel remaining import").assertIsDisplayed().assertHeightIsAtLeast(48.dp)
            compose.onNodeWithText("Keep importing").assertIsDisplayed().assertHeightIsAtLeast(48.dp).assertIsFocused()
        }
        assertEquals(emptyList<String>(), askedOfTheServer())
        compose.onNodeWithText("Cancel remaining import").performClick()
        assertEquals(listOf("CANCEL Incoming"), askedOfTheServer())
    }

    @Test
    fun theQuestionStaysOpenWhenThePhoneIsTurned() = assertTheQuestionStaysOpenWhenThePhoneIsTurned(1f)

    @Test
    fun theQuestionStaysOpenInLargeTextToo() = assertTheQuestionStaysOpenWhenThePhoneIsTurned(2f)

    @Test
    @Config(qualifiers = "de-w640dp-h320dp-land-xhdpi")
    fun theQuestionCanBeReadAndAnsweredInLargeTextOnASmallPhoneThatLiesDown() {
        RuntimeEnvironment.setFontScale(2f)
        show(libraryImports(importCard()))
        menuOf("Incoming").performScrollTo().performClick()
        compose.onNodeWithText("Restlichen Import abbrechen…").performScrollTo().performClick()
        compose.saveScreen("turned-question-small")
        val said = compose.onNodeWithText("Soulbeet beendet noch", substring = true)
        val layouts = mutableListOf<TextLayoutResult>()
        said.fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
        assertFalse("the question is cut off", layouts.single().didOverflowHeight)
        for (answer in listOf("Restlichen Import abbrechen", "Weiter importieren")) {
            compose.onNodeWithText(answer).assertIsDisplayed().assertHeightIsAtLeast(48.dp)
        }
    }

    private fun assertDetailsStayOpenWhenThePhoneIsTurned(textSize: Float) {
        RuntimeEnvironment.setFontScale(textSize)
        show(libraryImports(running))
        for ((title, detail) in listOf("Incoming" to "/music/library", "Greenhouse Radio" to "/music/Incoming/Greenhouse Radio.flac")) {
            menuOf(title).performScrollTo().performClick()
            compose.onNodeWithText("Details").performClick()
            turnThereAndBack { compose.onNodeWithText(detail).performScrollTo().assertIsDisplayed() }
            compose.onNodeWithText("Close").performClick()
            compose.onNodeWithText(detail).assertDoesNotExist()
        }
    }

    @Test
    fun theDetailsStayOpenWhenThePhoneIsTurned() = assertDetailsStayOpenWhenThePhoneIsTurned(1f)

    @Test
    fun theDetailsStayOpenInLargeTextToo() = assertDetailsStayOpenWhenThePhoneIsTurned(2f)

    @Test
    fun theFocusIsNotTakenAgainWhenThePhoneIsTurned() {
        show(libraryImports(importCard(open = openSongs(FfiOpenKind.FAILED, failedSong("Low Water"), failed = 1))))
        named("Try again: Low Water").requestFocus()
        becomes(libraryImports(importCard(imported = 7, turn = 1)))
        compose.onNodeWithText("Incoming", substring = true).assertIsFocused()
        turnThereAndBack { compose.onNodeWithText("Incoming", substring = true).assertIsDisplayed().assertIsNotFocused() }
    }

    /** Everything on the left and on the right of a card ends on one line, 14 dp inside it. */
    private fun assertOneMargin(pause: String, both: List<String>, button: String, song: String, next: String) {
        val width = RuntimeEnvironment.getApplication().resources.configuration.screenWidthDp.dp
        val left = 20.dp + 14.dp
        val right = width - left
        val main = named(button).at()
        assertEquals("left of $button", left.value, main.left.value, 0.5f)
        assertEquals("right of $button", right.value, main.right.value, 0.5f)
        val (first, second) = both.map { named(it).at() }
        assertEquals("left of the switch", left.value, first.left.value, 3f)
        assertEquals("right of the switch", right.value, second.right.value, 3f)
        assertEquals("the switch in one line", first.top, second.top)
        // Targets of dots and arrows end with the card.
        for (name in listOf(menuName("Incoming"), menuName(song), next)) {
            val at = named(name).at()
            assertTrue("$name ends at ${at.right}, the card at ${width - 20.dp}", at.right <= width - 20.dp + 0.5.dp)
        }
        assertTrue(named(pause).at().right <= right)
    }

    private fun menuName(title: String) = when (RuntimeEnvironment.getApplication().resources.configuration.locales[0].language) {
        "de" -> "Mehr Optionen für $title"
        else -> "More options for $title"
    }

    private fun several() = importCard(
        open = openSongs(FfiOpenKind.FAILED, failedSong("Greenhouse Radio"), needsMatch = 1, failed = 3, place = 2),
    )

    private fun assertEnglishMargin(name: String) {
        show(libraryImports(several()))
        assertOneMargin(
            pause = "Pause import: Incoming",
            both = listOf("Needs a match, 1, Incoming", "Failed, 3, Incoming"),
            button = "Try again: Greenhouse Radio",
            song = "Greenhouse Radio",
            next = "Next song",
        )
        compose.saveScreen(name)
        val before = listOf("Failed, 3, Incoming", "Next song", "Pause import: Incoming").map { named(it).at() }
        val last = openSongs(FfiOpenKind.FAILED, failedSong("Low Water"), needsMatch = 1, failed = 3, place = 3)
        becomes(libraryImports(importCard(open = last)))
        assertEquals(before, listOf("Failed, 3, Incoming", "Next song", "Pause import: Incoming").map { named(it).at() })
        becomes(libraryImports(importCard(FfiImportStatus.PAUSED, last)))
        val resumed = listOf("Failed, 3, Incoming", "Next song", "Resume import: Incoming").map { named(it).at() }
        assertEquals(before, resumed)
    }

    @Test
    fun everythingEndsOnOneMarginAndStaysThere() = assertEnglishMargin("import-several")

    @Test
    @Config(qualifiers = "en-w320dp-h700dp-xhdpi")
    fun aNarrowPhoneKeepsTheMargin() = assertEnglishMargin("import-320")

    @Test
    @Config(qualifiers = "de-w320dp-h700dp-xhdpi")
    fun aNarrowGermanPhoneKeepsTheMargin() {
        show(libraryImports(several()))
        assertOneMargin(
            pause = "Import pausieren: Incoming",
            both = listOf("Abgleich nötig, 1, Incoming", "Fehlgeschlagen, 3, Incoming"),
            button = "Erneut versuchen: Greenhouse Radio",
            song = "Greenhouse Radio",
            next = "Nächster Titel",
        )
        compose.saveScreen("import-320-de")
    }

    @Test
    @Config(qualifiers = "de-w320dp-h700dp-xhdpi")
    fun aLongHeadingStaysInOneLineAndThePlaceGoesBelowIt() {
        show(libraryImports(importCard(open = openSongs(FfiOpenKind.FAILED, failedSong("Low Water"), failed = 3))))
        val heading = compose.onNodeWithText("Fehlgeschlagen").at()
        val place = compose.onNodeWithText("1 von 3").at()
        assertTrue("$heading is one line high", heading.bottom - heading.top < 24.dp)
        assertTrue("$place is below $heading", place.top >= heading.bottom)
        assertEquals("both start at the margin", 34f, place.left.value, 0.5f)
        compose.saveScreen("import-one-kind-320-de")
    }

    @Test
    @Config(qualifiers = "en-w900dp-h1200dp-xhdpi")
    fun onATabletTheButtonsStandInOneColumn() {
        show(libraryImports(several()))
        assertOneColumn("Pause import: Incoming", "Try again: Greenhouse Radio")
        compose.saveScreen("import-tablet")
    }

    @Test
    @Config(qualifiers = "de-w900dp-h1200dp-xhdpi")
    fun onAGermanTabletTheButtonsStandInOneColumnWhateverTheySay() {
        fun card(sent: FfiImportSent? = null) = libraryImports(
            importCard(open = openSongs(FfiOpenKind.FAILED, failedSong("Low Water", sent = sent), failed = 1)),
        )
        show(card())
        val before = assertOneColumn("Import pausieren: Incoming", "Erneut versuchen: Low Water")
        becomes(card(FfiImportSent.IMPORT))
        assertEquals(before, assertOneColumn("Import pausieren: Incoming", "Wird importiert…: Low Water"))
        becomes(card(FfiImportSent.REMOVE))
        assertEquals(before, assertOneColumn("Import pausieren: Incoming", "Aus der Liste entfernen: Low Water"))
    }

    private fun assertOneColumn(above: String, below: String): Pair<Dp, Dp> {
        val (top, bottom) = named(above).at() to named(below).at()
        assertEquals(top.left, bottom.left)
        assertEquals(top.right, bottom.right)
        return top.left to top.right
    }
}
