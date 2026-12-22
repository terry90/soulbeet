package org.soulbeet.app.ui

import android.os.SystemClock
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.unit.DpRect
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
import org.soulbeet.app.AppUiState
import org.soulbeet.app.AskedOfImports
import org.soulbeet.app.data.LibraryImportRefusal
import org.soulbeet.app.data.withLibraryImports
import org.soulbeet.app.failedSong
import org.soulbeet.app.importCard
import org.soulbeet.app.importSong
import org.soulbeet.app.libraryImports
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
import org.soulbeet.core.FfiTransferSnapshot

/** SOULBEET_SCREENSHOT_DIR saves the sheet. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class LibraryImportCardsTest {
    @get:Rule val compose = createComposeRule()

    private val state = mutableStateOf(AppUiState())
    private val asked = mutableListOf<String>()

    private val actions = AskedOfImports(asked)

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

    private fun show(imports: FfiLibraryImports) {
        // Buttons take focus for a keyboard or a remote only.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        update(imports)
        compose.setContent {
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
                    onResolveImportChoice = { _, _ -> },
                    importActions = actions,
                )
            }
        }
        compose.focusSheet()
        asked.clear()
    }

    private fun becomes(imports: FfiLibraryImports) {
        compose.runOnIdle { update(imports) }
        compose.waitForIdle()
    }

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
        named("Choose match: Night Garden").performClick()
        named("Hide matches: Night Garden").assertIsDisplayed()
        compose.saveScreen("import-picker")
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
    }

    @Test
    fun whyTheServerRefusedStandsUnderWhatWasAsked() {
        show(libraryImports(running))
        compose.runOnIdle {
            val imports = state.value.libraryImports
            state.value = state.value.copy(
                libraryImports = imports.copy(
                    refusals = mapOf(
                        "import-Incoming" to LibraryImportRefusal(FfiImportStatus.RUNNING, "Not paused"),
                        "Greenhouse Radio" to LibraryImportRefusal(FfiImportReason.LOOKUP_DOWN, "Not imported"),
                    ),
                ),
            )
        }
        assertTrue(compose.onNodeWithText("Not paused").at().bottom < named("Failed, 1, Incoming").at().top)
        assertTrue(compose.onNodeWithText("Not imported").at().top > named("Try again: Greenhouse Radio").at().bottom)
        compose.saveScreen("import-refused")
    }

    @Test
    fun aStoppedImportWithoutMatchingAsksForTags() {
        val song = importSong("Untitled 07", FfiImportReason.MISSING_TAGS)
        val open = openSongs(FfiOpenKind.NEEDS_MATCH, song, needsMatch = 1)
        show(libraryImports(importCard(FfiImportStatus.FAILED, open, done = 3, isRegisterOnly = true)))
        compose.onNodeWithText("Failed · 3 of 12 processed").assertIsDisplayed()
        compose.onNodeWithText("The import stopped").assertIsDisplayed()
        compose.onNodeWithText("Needs tags").assertIsDisplayed()
        named("Pause import: Incoming").assertDoesNotExist()
        compose.saveScreen("import-stopped")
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
    @Config(qualifiers = "en-w900dp-h1200dp-xhdpi")
    fun onATabletTheButtonsStandInOneColumn() {
        show(libraryImports(several()))
        val pause = named("Pause import: Incoming").at()
        val again = named("Try again: Greenhouse Radio").at()
        assertEquals(pause.left, again.left)
        assertEquals(pause.right, again.right)
        compose.saveScreen("import-tablet")
    }
}
